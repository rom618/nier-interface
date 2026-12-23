use crate::config::Config;
use crate::error::{ServiceError, ServiceResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use utoipa::ToSchema;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

pub const KEEP_RELEASES: usize = 3;
pub const STATE_FILE: &str = "update-state.json";
pub const TARBALL: &str = "nier-linux-x86_64.tar.gz";
pub const STALE_RETRIES: u32 = 3;
pub const STALE_RETRY_SECS: u64 = 20;
pub const STALL_SECS: u64 = 600;
pub const STATE_REFRESH_SECS: u64 = 60;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Latest {
    pub build: String,
    pub commit: String,
    pub subject: String,
    pub sha256: String,
    #[serde(default)]
    pub claude_version: Option<String>,
    #[serde(default)]
    pub committed_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Running,
    Done,
    Failed,
    RolledBack,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, ToSchema)]
pub struct UpdateState {
    pub state: Phase,
    pub build: String,
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub at: i64,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub url: String,
    pub dir: PathBuf,
    pub current_build: String,
    pub current_time: i64,
    pub systemctl: String,
    pub health_url: String,
    pub health_wait: Duration,
    pub health_every: Duration,
    pub drain_wait: Duration,
    pub retry_delay: Duration,
    pub stall: Duration,
    pub state_refresh: Duration,
    pub db_path: PathBuf,
}

impl Options {
    pub fn from_config(config: &Config) -> Option<Self> {
        let url = config.update_url.clone()?;
        Some(Self {
            url,
            dir: config.update_dir.clone(),
            current_build: crate::BUILD_ID.to_string(),
            current_time: crate::build_time(),
            systemctl: config.systemctl_bin.clone(),
            health_url: format!("http://{}/api/health", config.http_addr),
            health_wait: Duration::from_secs(60),
            health_every: Duration::from_secs(1),
            drain_wait: Duration::from_secs(120),
            retry_delay: Duration::from_secs(STALE_RETRY_SECS),
            stall: Duration::from_secs(STALL_SECS),
            state_refresh: Duration::from_secs(STATE_REFRESH_SECS),
            db_path: config.db_path.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub current: String,
    pub latest: Latest,
    pub available: bool,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Unchanged,
    Updated { build: String },
}

pub fn is_newer(current_build: &str, current_time: i64, latest: &Latest) -> bool {
    !latest.build.is_empty() && latest.build != current_build && latest.committed_at.is_some_and(|t| t > current_time)
}

fn http(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder().timeout(timeout).build()?)
}

pub async fn fetch_latest(url: &str) -> anyhow::Result<Latest> {
    let res = http(Duration::from_secs(10))?.get(format!("{}/latest.json", url.trim_end_matches('/'))).send().await?.error_for_status()?;
    Ok(res.json::<Latest>().await?)
}

pub async fn check(url: &str, current: &str, current_time: i64) -> anyhow::Result<Check> {
    let latest = fetch_latest(url).await?;
    let available = is_newer(current, current_time, &latest);
    Ok(Check { current: current.to_string(), latest, available })
}

pub fn read_state(dir: &Path) -> Option<UpdateState> {
    serde_json::from_slice(&std::fs::read(dir.join(STATE_FILE)).ok()?).ok()
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

fn write_state(dir: &Path, state: Phase, build: &str, step: &str, error: Option<String>) {
    let value = UpdateState { state, build: build.into(), step: step.into(), error, at: now() };
    let _ = std::fs::create_dir_all(dir);
    let tmp = dir.join(format!("{STATE_FILE}.tmp"));
    if let Ok(bytes) = serde_json::to_vec(&value) {
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join(STATE_FILE));
        }
    }
}

async fn download(url: &str, dest: &Path) -> anyhow::Result<String> {
    let mut res = http(Duration::from_secs(900))?.get(format!("{}/{TARBALL}", url.trim_end_matches('/'))).send().await?.error_for_status()?;
    let mut file = tokio::fs::File::create(dest).await?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = res.chunk().await? {
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(hex::encode(hasher.finalize()))
}

async fn unpack(tarball: &Path, dir: &Path, build: &str) -> anyhow::Result<PathBuf> {
    let releases = dir.join("releases");
    let tmp = releases.join(format!("{build}.tmp"));
    let final_dir = releases.join(build);
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    std::fs::create_dir_all(&tmp)?;
    let status = tokio::process::Command::new("tar").arg("-xzf").arg(tarball).arg("-C").arg(&tmp).status().await?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&tmp);
        anyhow::bail!("tar failed: {status}");
    }
    if !tmp.join("nier").is_file() {
        let _ = std::fs::remove_dir_all(&tmp);
        anyhow::bail!("the release holds no nier binary");
    }
    if final_dir.exists() {
        std::fs::remove_dir_all(&final_dir)?;
    }
    std::fs::rename(&tmp, &final_dir)?;
    Ok(final_dir)
}

fn current_link(dir: &Path) -> PathBuf {
    dir.join("current")
}

fn switch_current(dir: &Path, target: &Path) -> anyhow::Result<()> {
    let fresh = dir.join("current.new");
    let _ = std::fs::remove_file(&fresh);
    std::os::unix::fs::symlink(target, &fresh)?;
    std::fs::rename(&fresh, current_link(dir))?;
    Ok(())
}

fn install_client(dir: &Path, release: &Path) -> anyhow::Result<()> {
    let built = release.join("nier-client");
    if !built.is_file() {
        return Ok(());
    }
    let tmp = dir.join("nier-client.tmp");
    std::fs::copy(&built, &tmp)?;
    std::fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    std::fs::rename(&tmp, dir.join("nier-client"))?;
    Ok(())
}

async fn systemctl(bin: &str, args: &[&str]) -> anyhow::Result<()> {
    let status = tokio::process::Command::new(bin).arg("--user").args(args).status().await?;
    if !status.success() {
        anyhow::bail!("systemctl {} failed: {status}", args.join(" "));
    }
    Ok(())
}

async fn restart(bin: &str) -> anyhow::Result<()> {
    systemctl(bin, &["daemon-reload"]).await?;
    systemctl(bin, &["restart", "nier"]).await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Depth {
    Open,
    Backup,
    Migrate,
    Startup,
    Ready,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub ready: bool,
    pub ok: bool,
    pub step: Option<String>,
    pub done: Option<u64>,
    pub total: Option<u64>,
    pub pending: Vec<i64>,
    pub io: Option<u64>,
    pub pid: Option<u32>,
}

impl Answer {
    pub fn from_json(v: &serde_json::Value, build: &str) -> Option<Self> {
        if v["build"] != build {
            return None;
        }
        Some(Self {
            ready: v["phase"] != "migrating",
            ok: v["ok"] == true,
            step: v["step"].as_str().map(str::to_string),
            done: v["done"].as_u64(),
            total: v["total"].as_u64(),
            pending: v["pending"].as_array().map(|a| a.iter().filter_map(|n| n.as_i64()).collect()).unwrap_or_default(),
            io: v["io"].as_u64(),
            pid: v["pid"].as_u64().map(|p| p as u32),
        })
    }

    fn depth(&self) -> Depth {
        if self.ready {
            return Depth::Ready;
        }
        match self.step.as_deref() {
            Some("backup") => Depth::Backup,
            Some("migrate") => Depth::Migrate,
            Some("startup") => Depth::Startup,
            _ => Depth::Open,
        }
    }

    fn line(&self) -> String {
        match self.depth() {
            Depth::Open => "starting: opening the database".to_string(),
            Depth::Backup => format!("database: backup {}/{} MB", self.done.unwrap_or(0) >> 20, self.total.unwrap_or(0) >> 20),
            Depth::Migrate => format!("database: applying {}", self.pending.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")),
            Depth::Startup => "startup tasks".to_string(),
            Depth::Ready => "ready".to_string(),
        }
    }

    fn label(&self) -> &'static str {
        match self.depth() {
            Depth::Open => "open",
            Depth::Backup => "backup",
            Depth::Migrate => "migrate",
            Depth::Startup => "startup",
            Depth::Ready => "ready",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Wait,
    Healthy,
    Rollback(String),
    Keep(String),
}

pub struct Watch {
    build: String,
    started: Instant,
    last_answer: Option<Instant>,
    mark: Option<(Option<String>, Option<u64>, Option<u64>)>,
    mark_at: Instant,
    pid: Option<u32>,
    deepest: Option<Depth>,
    ready_at: Option<Instant>,
}

fn span(d: Duration) -> String {
    match (d.as_secs(), d.as_millis()) {
        (s, _) if s >= 60 && s % 60 == 0 => format!("{} min", s / 60),
        (s, _) if s > 0 => format!("{s}s"),
        (_, ms) => format!("{ms}ms"),
    }
}

impl Watch {
    pub fn new(now: Instant, build: &str) -> Self {
        Self { build: build.to_string(), started: now, last_answer: None, mark: None, mark_at: now, pid: None, deepest: None, ready_at: None }
    }

    fn fail_by_depth(&self, reason: String) -> Verdict {
        match self.deepest {
            Some(Depth::Migrate | Depth::Startup) => Verdict::Keep(reason),
            _ => Verdict::Rollback(reason),
        }
    }

    pub fn see(&mut self, now: Instant, answer: Option<Answer>, o: &Options) -> Verdict {
        let Some(answer) = answer else {
            return match self.last_answer {
                None if now - self.started >= o.health_wait => Verdict::Rollback(format!("the service did not report build {} within {}s", self.build, o.health_wait.as_secs())),
                Some(last) if now - last >= o.stall => Verdict::Rollback("the service stopped answering".to_string()),
                _ => Verdict::Wait,
            };
        };
        self.last_answer = Some(now);
        if let Some(first) = self.pid {
            if answer.pid.is_some_and(|p| p != first) {
                return Verdict::Rollback("the service restarted".to_string());
            }
        } else {
            self.pid = answer.pid;
        }
        let depth = answer.depth();
        self.deepest = Some(self.deepest.map_or(depth, |d| d.max(depth)));
        if answer.ready {
            let since = *self.ready_at.get_or_insert(now);
            if answer.ok {
                return Verdict::Healthy;
            }
            if now - since >= o.health_wait {
                return Verdict::Rollback(format!("the service answered but stayed unhealthy for {}s", o.health_wait.as_secs()));
            }
            return Verdict::Wait;
        }
        let mark = (answer.step.clone(), answer.done, answer.io);
        if self.mark.as_ref() != Some(&mark) {
            self.mark = Some(mark);
            self.mark_at = now;
            return Verdict::Wait;
        }
        if now - self.mark_at >= o.stall {
            return self.fail_by_depth(format!("the database update made no progress for {} (step {})", span(o.stall), answer.label()));
        }
        Verdict::Wait
    }
}

async fn wait_new(o: &Options, build: &str, log: &dyn Fn(&str)) -> anyhow::Result<Verdict> {
    let client = http(Duration::from_secs(5))?;
    let mut watch = Watch::new(Instant::now(), build);
    let mut shown: Option<&'static str> = None;
    let mut written = Instant::now();
    loop {
        let answer = match client.get(&o.health_url).send().await {
            Ok(res) => res.json::<serde_json::Value>().await.ok().and_then(|v| Answer::from_json(&v, build)),
            Err(_) => None,
        };
        let now = Instant::now();
        if let Some(a) = &answer {
            let changed = shown != Some(a.label());
            if changed || now - written >= o.state_refresh {
                if changed {
                    log(&a.line());
                }
                write_state(&o.dir, Phase::Running, build, &format!("health:{}", a.label()), None);
                shown = Some(a.label());
                written = now;
            }
        }
        let verdict = watch.see(now, answer, o);
        if verdict != Verdict::Wait {
            return Ok(verdict);
        }
        tokio::time::sleep(o.health_every).await;
    }
}

async fn drained(o: &Options, log: &dyn Fn(&str)) -> bool {
    let Ok(client) = http(Duration::from_secs(5)) else { return true };
    let deadline = tokio::time::Instant::now() + o.drain_wait;
    let mut announced = false;
    loop {
        let delivering = match client.get(&o.health_url).send().await {
            Ok(res) => res.json::<serde_json::Value>().await.ok().and_then(|v| v["delivering"].as_u64()).unwrap_or(0),
            Err(_) => 0,
        };
        if delivering == 0 {
            return true;
        }
        if !announced {
            log(&format!("waiting for {delivering} message(s) to be delivered"));
            announced = true;
        }
        if tokio::time::Instant::now() >= deadline {
            log(&format!("{delivering} message(s) still being delivered after {}s; restarting anyway", o.drain_wait.as_secs()));
            return false;
        }
        tokio::time::sleep(o.health_every).await;
    }
}

fn prune(dir: &Path, protect: &[PathBuf]) {
    let Ok(read) = std::fs::read_dir(dir.join("releases")) else { return };
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = read
        .flatten()
        .filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().ends_with(".tmp"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in found.into_iter().skip(KEEP_RELEASES) {
        if protect.iter().any(|p| p == &path) {
            continue;
        }
        let _ = std::fs::remove_dir_all(path);
    }
}

async fn fetch_verified(o: &Options, first: Latest, tarball: &Path, log: &dyn Fn(&str)) -> anyhow::Result<Latest> {
    let mut latest = first;
    let mut retries = 0;
    loop {
        log(&format!("downloading {}", latest.build));
        write_state(&o.dir, Phase::Running, &latest.build, "download", None);
        let sum = match download(&o.url, tarball).await {
            Ok(s) => s,
            Err(e) => {
                let _ = std::fs::remove_file(tarball);
                return Err(fail_state(o, &latest.build, "download", e));
            }
        };
        if sum.eq_ignore_ascii_case(&latest.sha256) {
            return Ok(latest);
        }
        let _ = std::fs::remove_file(tarball);
        let mismatch = anyhow::anyhow!("sha256 mismatch: expected {}, got {sum}", latest.sha256);
        if retries >= STALE_RETRIES {
            return Err(fail_state(o, &latest.build, "verify", mismatch));
        }
        retries += 1;
        log(&format!("{mismatch}; retrying in {}s ({retries}/{STALE_RETRIES})", o.retry_delay.as_secs()));
        tokio::time::sleep(o.retry_delay).await;
        latest = fetch_latest(&o.url).await.map_err(|e| fail_state(o, &latest.build, "download", e))?;
    }
}

fn fail_state(o: &Options, build: &str, step: &str, e: anyhow::Error) -> anyhow::Error {
    let msg = format!("{step}: {e}");
    write_state(&o.dir, Phase::Failed, build, step, Some(msg.clone()));
    anyhow::anyhow!(msg)
}

async fn recover(o: &Options, build: &str, old: Option<&Path>, step: &str, msg: String, log: &dyn Fn(&str)) -> anyhow::Error {
    let Some(old) = old else {
        write_state(&o.dir, Phase::Failed, build, step, Some(msg.clone()));
        return anyhow::anyhow!(msg);
    };
    if matches!(step, "restart" | "health") {
        return guarded_rollback(o, build, old, step, msg, log).await;
    }
    log(&format!("{msg}; rolling back"));
    let _ = switch_current(&o.dir, old);
    drained(o, log).await;
    let _ = restart(&o.systemctl).await;
    write_state(&o.dir, Phase::RolledBack, build, step, Some(msg.clone()));
    anyhow::anyhow!(msg)
}

async fn guarded_rollback(o: &Options, build: &str, old: &Path, step: &str, msg: String, log: &dyn Fn(&str)) -> anyhow::Error {
    log(&format!("{msg}; rolling back"));
    drained(o, log).await;
    if let Err(e) = systemctl(&o.systemctl, &["stop", "nier"]).await {
        return fail_state(o, build, "rollback", e);
    }
    let keep = match crate::db::unknown_applied(&o.db_path).await {
        Ok(versions) if versions.is_empty() && old.file_name().is_some_and(|n| n == o.current_build.as_str()) => None,
        Ok(versions) if versions.is_empty() => Some(format!("{msg}; the previous release {} is not build {}: kept {build}", old.display(), o.current_build)),
        Ok(versions) => Some(format!("{msg}; the database already has version(s) {versions:?}, which build {} does not know: kept {build}", o.current_build)),
        Err(e) => Some(format!("{msg}; the database could not be read ({e}): kept {build}")),
    };
    let Some(reason) = keep else {
        if let Err(e) = switch_current(&o.dir, old) {
            return fail_state(o, build, "rollback", e);
        }
        if let Err(e) = restart_stopped(&o.systemctl).await {
            return fail_state(o, build, "rollback", e);
        }
        write_state(&o.dir, Phase::RolledBack, build, step, Some(msg.clone()));
        return anyhow::anyhow!(msg);
    };
    log(&reason);
    if let Err(e) = restart_stopped(&o.systemctl).await {
        return fail_state(o, build, "rollback", e);
    }
    write_state(&o.dir, Phase::Failed, build, "kept", Some(reason.clone()));
    anyhow::anyhow!(reason)
}

async fn restart_stopped(bin: &str) -> anyhow::Result<()> {
    systemctl(bin, &["daemon-reload"]).await?;
    systemctl(bin, &["start", "nier"]).await
}

pub async fn apply(o: &Options, log: &dyn Fn(&str)) -> anyhow::Result<Outcome> {
    let latest = fetch_latest(&o.url).await?;
    if !is_newer(&o.current_build, o.current_time, &latest) {
        if read_state(&o.dir).is_some_and(|s| s.state == Phase::Running) {
            write_state(&o.dir, Phase::Done, &o.current_build, "current", None);
        }
        log(&format!("already on {}", o.current_build));
        return Ok(Outcome::Unchanged);
    }
    std::fs::create_dir_all(o.dir.join("releases")).map_err(|e| fail_state(o, &latest.build, "prepare", e.into()))?;
    let tarball = o.dir.join(format!("{TARBALL}.part"));
    let latest = fetch_verified(o, latest, &tarball, log).await?;
    let build = latest.build.clone();
    let fail = |step: &str, e: anyhow::Error| fail_state(o, &build, step, e);
    log("unpacking");
    write_state(&o.dir, Phase::Running, &build, "unpack", None);
    let unpacked = unpack(&tarball, &o.dir, &build).await;
    let _ = std::fs::remove_file(&tarball);
    let release = unpacked.map_err(|e| fail("unpack", e))?;
    write_state(&o.dir, Phase::Running, &build, "drain", None);
    drained(o, log).await;
    let link = current_link(&o.dir);
    let old_target = std::fs::read_link(&link).ok();
    log("switching");
    write_state(&o.dir, Phase::Running, &build, "switch", None);
    let relative = PathBuf::from("releases").join(&build);
    let go = async {
        switch_current(&o.dir, &relative).map_err(|e| ("switch", e))?;
        install_client(&o.dir, &release).map_err(|e| ("install-client", e))?;
        log("restarting");
        write_state(&o.dir, Phase::Running, &build, "restart", None);
        restart(&o.systemctl).await.map_err(|e| ("restart", e))?;
        log("waiting for health");
        write_state(&o.dir, Phase::Running, &build, "health", None);
        wait_new(o, &build, log).await.map_err(|e| ("health", e))
    };
    let verdict = match go.await {
        Ok(v) => v,
        Err((step, e)) => return Err(recover(o, &build, old_target.as_deref(), step, format!("{step}: {e}"), log).await),
    };
    match verdict {
        Verdict::Wait => unreachable!("wait_new returns only a final verdict"),
        Verdict::Healthy => {}
        Verdict::Keep(r) => {
            let msg = format!("{r}; the database update had started, so the old build may no longer start on it: {build} keeps running");
            write_state(&o.dir, Phase::Failed, &build, "kept", Some(msg.clone()));
            log(&msg);
            anyhow::bail!(msg);
        }
        Verdict::Rollback(r) => return Err(recover(o, &build, old_target.as_deref(), "health", format!("health: {r}"), log).await),
    }
    let mut protect = vec![release];
    if let Some(old) = &old_target {
        protect.push(o.dir.join(old));
    }
    prune(&o.dir, &protect);
    write_state(&o.dir, Phase::Done, &build, "done", None);
    log(&format!("updated to {build}"));
    Ok(Outcome::Updated { build })
}

pub const CACHE_SECS: u64 = 600;
pub const STALE_RUNNING_SECS: i64 = 900;

#[derive(Default)]
pub struct Cache {
    latest: Mutex<Option<(std::time::Instant, Latest)>>,
    pub claude: Mutex<Option<(std::time::Instant, Option<String>)>>,
}

impl Cache {
    fn fresh(&self) -> Option<Latest> {
        let g = self.latest.lock().unwrap();
        g.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(CACHE_SECS)).map(|(_, l)| l.clone())
    }

    fn stale(&self) -> Option<Latest> {
        self.latest.lock().unwrap().as_ref().map(|(_, l)| l.clone())
    }

    fn put(&self, latest: Latest) {
        *self.latest.lock().unwrap() = Some((std::time::Instant::now(), latest));
    }
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StatusView {
    pub enabled: bool,
    pub current: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<UpdateState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_version: Option<String>,
    pub checked_with: String,
    pub claude_newer: bool,
}

fn running(state: &UpdateState, at: i64) -> bool {
    state.state == Phase::Running && at - state.at < STALE_RUNNING_SECS
}

pub async fn latest(url: &str, cache: &Cache) -> Option<Latest> {
    match cache.fresh() {
        Some(l) => Some(l),
        None => match fetch_latest(url).await {
            Ok(l) => {
                cache.put(l.clone());
                Some(l)
            }
            Err(_) => cache.stale(),
        },
    }
}

pub async fn status(config: &Config, cache: &Cache) -> StatusView {
    let current = crate::BUILD_ID.to_string();
    let Some(url) = config.update_url.as_deref() else {
        return StatusView { enabled: false, current, latest: None, available: false, state: None, claude_version: None, checked_with: String::new(), claude_newer: false };
    };
    let latest = latest(url, cache).await;
    let available = latest.as_ref().is_some_and(|l| is_newer(&current, crate::build_time(), l));
    let mut state = read_state(&config.update_dir);
    if let Some(s) = state.as_mut() {
        if s.state == Phase::Running && !running(s, now()) {
            s.state = Phase::Failed;
            s.error = Some("the update stopped without finishing".into());
        }
    }
    StatusView { enabled: true, current, latest: latest.map(|l| l.build), available, state, claude_version: None, checked_with: String::new(), claude_newer: false }
}

pub async fn start(config: &Config) -> ServiceResult<()> {
    if config.update_url.is_none() {
        return Err(ServiceError::NotFound);
    }
    if read_state(&config.update_dir).is_some_and(|s| running(&s, now())) {
        return Err(ServiceError::Conflict("an update is already running".into()));
    }
    write_state(&config.update_dir, Phase::Running, "", "queued", None);
    let status = tokio::process::Command::new(&config.systemctl_bin).args(["--user", "start", "--no-block", "nier-update.service"]).status().await;
    match status {
        Ok(s) if s.success() => Ok(()),
        other => {
            let why = match other {
                Ok(s) => format!("systemctl start nier-update.service failed: {s}"),
                Err(e) => format!("systemctl start nier-update.service failed: {e}"),
            };
            write_state(&config.update_dir, Phase::Failed, "", "queued", Some(why.clone()));
            Err(ServiceError::Internal(why))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_state_older_than_the_limit_no_longer_counts_as_running() {
        let s = UpdateState { state: Phase::Running, build: "a".into(), step: "x".into(), error: None, at: 1000 };
        assert!(running(&s, 1000 + STALE_RUNNING_SECS - 1));
        assert!(!running(&s, 1000 + STALE_RUNNING_SECS));
        assert!(!running(&UpdateState { state: Phase::Done, ..s }, 1000));
    }

    #[test]
    fn the_cache_serves_a_fresh_answer_and_keeps_an_old_one_as_fallback() {
        let c = Cache::default();
        assert_eq!(c.fresh(), None);
        let l = Latest { build: "b".into(), commit: "c".into(), subject: "s".into(), sha256: "h".into(), claude_version: None, committed_at: None };
        c.put(l.clone());
        assert_eq!(c.fresh(), Some(l.clone()));
        *c.latest.lock().unwrap() = Some((std::time::Instant::now() - Duration::from_secs(CACHE_SECS + 1), l.clone()));
        assert_eq!(c.fresh(), None);
        assert_eq!(c.stale(), Some(l));
    }

    #[test]
    fn a_build_is_newer_only_when_it_differs_and_was_committed_later() {
        let latest = |build: &str, committed_at: Option<i64>| Latest { build: build.into(), commit: "c".into(), subject: "s".into(), sha256: "h".into(), claude_version: None, committed_at };
        assert!(is_newer("aaa", 100, &latest("bbb", Some(101))));
        assert!(!is_newer("aaa", 100, &latest("bbb", Some(99))));
        assert!(!is_newer("aaa", 100, &latest("bbb", Some(100))));
        assert!(!is_newer("aaa", 100, &latest("aaa", Some(101))));
        assert!(!is_newer("aaa", 100, &latest("", Some(101))));
        assert!(!is_newer("aaa", 100, &latest("bbb", None)));
    }

    #[test]
    fn state_round_trips_and_a_missing_file_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_state(dir.path()), None);
        write_state(dir.path(), Phase::RolledBack, "abc", "health", Some("late".into()));
        let s = read_state(dir.path()).unwrap();
        assert_eq!((s.state, s.build.as_str(), s.step.as_str(), s.error.as_deref()), (Phase::RolledBack, "abc", "health", Some("late")));
        let raw = std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
        assert!(raw.contains("\"rolled_back\""));
        write_state(dir.path(), Phase::Done, "abc", "done", None);
        assert!(!std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap().contains("error"));
    }

    #[test]
    fn switching_replaces_the_link_and_prune_keeps_the_newest_and_the_protected() {
        let dir = tempfile::tempdir().unwrap();
        let releases = dir.path().join("releases");
        for (i, name) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            let p = releases.join(name);
            std::fs::create_dir_all(&p).unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i as u64);
            std::fs::File::open(&p).unwrap().set_modified(t).unwrap();
        }
        switch_current(dir.path(), Path::new("releases/a")).unwrap();
        switch_current(dir.path(), Path::new("releases/e")).unwrap();
        assert_eq!(std::fs::read_link(dir.path().join("current")).unwrap(), Path::new("releases/e"));
        prune(dir.path(), &[releases.join("a")]);
        let mut left: Vec<String> = std::fs::read_dir(&releases).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["a", "c", "d", "e"]);
    }

    fn opts() -> Options {
        Options {
            url: String::new(),
            dir: PathBuf::new(),
            current_build: "old".into(),
            current_time: 0,
            systemctl: String::new(),
            health_url: String::new(),
            health_wait: Duration::from_secs(60),
            health_every: Duration::from_secs(1),
            drain_wait: Duration::from_secs(120),
            retry_delay: Duration::from_secs(20),
            stall: Duration::from_secs(STALL_SECS),
            state_refresh: Duration::from_secs(STATE_REFRESH_SECS),
            db_path: PathBuf::new(),
        }
    }

    fn migrating(step: &str, done: u64) -> Option<Answer> {
        Some(Answer { step: Some(step.into()), done: Some(done), pid: Some(7), ..Answer::default() })
    }

    fn ready(ok: bool) -> Option<Answer> {
        Some(Answer { ready: true, ok, pid: Some(7), ..Answer::default() })
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn migrating_ten_minutes_with_progress_then_ready_is_healthy() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        for i in 0..=20 {
            assert_eq!(w.see(t0 + secs(i * 30), migrating("backup", i), &o), Verdict::Wait, "at {}s", i * 30);
        }
        assert_eq!(w.see(t0 + secs(601), ready(true), &o), Verdict::Healthy);
    }

    #[test]
    fn migrating_with_a_frozen_mark_in_migrate_keeps() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        assert_eq!(w.see(t0, migrating("migrate", 0), &o), Verdict::Wait);
        assert_eq!(w.see(t0 + secs(599), migrating("migrate", 0), &o), Verdict::Wait);
        let Verdict::Keep(why) = w.see(t0 + secs(600), migrating("migrate", 0), &o) else { panic!("expected Keep") };
        assert!(why.contains("no progress for 10 min (step migrate)"), "{why}");
    }

    #[test]
    fn a_frozen_backup_rolls_back() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        assert_eq!(w.see(t0, migrating("backup", 5), &o), Verdict::Wait);
        assert!(matches!(w.see(t0 + secs(600), migrating("backup", 5), &o), Verdict::Rollback(_)));
    }

    #[test]
    fn a_restart_rolls_back_at_any_step() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        w.see(t0, migrating("migrate", 0), &o);
        let again = Some(Answer { pid: Some(8), ..migrating("migrate", 0).unwrap() });
        assert!(matches!(w.see(t0 + secs(5), again, &o), Verdict::Rollback(why) if why == "the service restarted"));
        for step in ["backup", "startup"] {
            let mut w = Watch::new(t0, "new");
            w.see(t0, migrating(step, 0), &o);
            let again = Some(Answer { pid: Some(8), ..migrating(step, 1).unwrap() });
            assert!(matches!(w.see(t0 + secs(5), again, &o), Verdict::Rollback(why) if why == "the service restarted"), "{step}");
        }
    }

    #[test]
    fn no_answer_after_migrate_rolls_back() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        w.see(t0, migrating("migrate", 0), &o);
        assert_eq!(w.see(t0 + secs(599), None, &o), Verdict::Wait);
        assert!(matches!(w.see(t0 + secs(600), None, &o), Verdict::Rollback(why) if why == "the service stopped answering"));
    }

    #[test]
    fn ready_but_not_ok_for_the_wait_rolls_back() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        assert_eq!(w.see(t0, ready(false), &o), Verdict::Wait);
        assert_eq!(w.see(t0 + secs(59), ready(false), &o), Verdict::Wait);
        assert!(matches!(w.see(t0 + secs(60), ready(false), &o), Verdict::Rollback(_)));
    }

    #[test]
    fn no_answer_from_the_new_build_for_the_wait_rolls_back() {
        let (o, t0) = (opts(), Instant::now());
        let mut w = Watch::new(t0, "new");
        assert_eq!(w.see(t0 + secs(59), None, &o), Verdict::Wait);
        assert!(matches!(w.see(t0 + secs(60), None, &o), Verdict::Rollback(why) if why == "the service did not report build new within 60s"));
    }

    #[test]
    fn answers_from_another_build_count_as_none() {
        let other = serde_json::json!({"ok": true, "build": "old"});
        assert_eq!(Answer::from_json(&other, "new"), None);
        let mine = serde_json::json!({"ok": false, "phase": "migrating", "step": "backup", "done": 3, "total": 9, "pid": 4, "build": "new", "pending": [43]});
        let a = Answer::from_json(&mine, "new").unwrap();
        assert_eq!((a.ready, a.ok, a.step.as_deref(), a.done, a.total, a.pid, a.pending), (false, false, Some("backup"), Some(3), Some(9), Some(4), vec![43]));
        assert!(Answer::from_json(&serde_json::json!({"ok": true, "build": "new"}), "new").unwrap().ready);
    }
}
