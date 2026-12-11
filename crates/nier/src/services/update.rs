use crate::config::Config;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub const KEEP_RELEASES: usize = 3;
pub const STATE_FILE: &str = "update-state.json";
pub const TARBALL: &str = "nier-linux-x86_64.tar.gz";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Latest {
    pub build: String,
    pub commit: String,
    pub subject: String,
    pub sha256: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Running,
    Done,
    Failed,
    RolledBack,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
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
    pub systemctl: String,
    pub health_url: String,
    pub health_wait: Duration,
    pub health_every: Duration,
}

impl Options {
    pub fn from_config(config: &Config) -> Option<Self> {
        let url = config.update_url.clone()?;
        Some(Self {
            url,
            dir: config.update_dir.clone(),
            current_build: crate::BUILD_ID.to_string(),
            systemctl: "systemctl".into(),
            health_url: format!("http://{}/api/health", config.http_addr),
            health_wait: Duration::from_secs(60),
            health_every: Duration::from_secs(1),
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

pub fn is_newer(current: &str, latest: &str) -> bool {
    !latest.is_empty() && current != latest
}

fn http(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder().timeout(timeout).build()?)
}

pub async fn fetch_latest(url: &str) -> anyhow::Result<Latest> {
    let res = http(Duration::from_secs(10))?.get(format!("{}/latest.json", url.trim_end_matches('/'))).send().await?.error_for_status()?;
    Ok(res.json::<Latest>().await?)
}

pub async fn check(url: &str, current: &str) -> anyhow::Result<Check> {
    let latest = fetch_latest(url).await?;
    let available = is_newer(current, &latest.build);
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

async fn restart(systemctl: &str) -> anyhow::Result<()> {
    let status = tokio::process::Command::new(systemctl).args(["--user", "restart", "nier"]).status().await?;
    if !status.success() {
        anyhow::bail!("systemctl restart nier failed: {status}");
    }
    Ok(())
}

async fn healthy_on(o: &Options, build: &str) -> bool {
    let Ok(client) = http(Duration::from_secs(5)) else { return false };
    let deadline = tokio::time::Instant::now() + o.health_wait;
    loop {
        if let Ok(res) = client.get(&o.health_url).send().await {
            if let Ok(v) = res.json::<serde_json::Value>().await {
                if v["ok"] == true && v["build"] == build {
                    return true;
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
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

pub async fn apply(o: &Options, log: &dyn Fn(&str)) -> anyhow::Result<Outcome> {
    let latest = fetch_latest(&o.url).await?;
    if !is_newer(&o.current_build, &latest.build) {
        log(&format!("already on {}", o.current_build));
        return Ok(Outcome::Unchanged);
    }
    let build = latest.build.clone();
    let fail = |step: &str, e: anyhow::Error| {
        let msg = format!("{step}: {e}");
        write_state(&o.dir, Phase::Failed, &build, step, Some(msg.clone()));
        anyhow::anyhow!(msg)
    };
    std::fs::create_dir_all(o.dir.join("releases")).map_err(|e| fail("prepare", e.into()))?;
    log(&format!("downloading {build}"));
    write_state(&o.dir, Phase::Running, &build, "download", None);
    let tarball = o.dir.join(format!("{TARBALL}.part"));
    let got = download(&o.url, &tarball).await;
    let sum = match got {
        Ok(s) => s,
        Err(e) => {
            let _ = std::fs::remove_file(&tarball);
            return Err(fail("download", e));
        }
    };
    if !sum.eq_ignore_ascii_case(&latest.sha256) {
        let _ = std::fs::remove_file(&tarball);
        return Err(fail("verify", anyhow::anyhow!("sha256 mismatch: expected {}, got {sum}", latest.sha256)));
    }
    log("unpacking");
    write_state(&o.dir, Phase::Running, &build, "unpack", None);
    let unpacked = unpack(&tarball, &o.dir, &build).await;
    let _ = std::fs::remove_file(&tarball);
    let release = unpacked.map_err(|e| fail("unpack", e))?;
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
        if !healthy_on(o, &build).await {
            return Err(("health", anyhow::anyhow!("the service did not report build {build} within {}s", o.health_wait.as_secs())));
        }
        Ok(())
    };
    if let Err((step, e)) = go.await {
        let msg = format!("{step}: {e}");
        let Some(old) = old_target else {
            write_state(&o.dir, Phase::Failed, &build, step, Some(msg.clone()));
            anyhow::bail!(msg);
        };
        log(&format!("{msg}; rolling back"));
        let _ = switch_current(&o.dir, &old);
        let _ = restart(&o.systemctl).await;
        write_state(&o.dir, Phase::RolledBack, &build, step, Some(msg.clone()));
        anyhow::bail!(msg);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_is_newer_when_it_differs_and_is_not_empty() {
        assert!(is_newer("aaa", "bbb"));
        assert!(!is_newer("aaa", "aaa"));
        assert!(!is_newer("aaa", ""));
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
}
