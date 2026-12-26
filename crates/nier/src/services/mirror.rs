use crate::config::Config;
use crate::util::time::unix_parts;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const DB_NEXT: &str = "nier.db.next";
pub const DB_LIVE: &str = "nier.db";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Target {
    pub host: String,
    pub path: String,
}

pub trait Runner {
    fn run(&self, program: &str, args: &[String]) -> Result<(), String>;
}

pub struct RealRunner;

impl Runner for RealRunner {
    fn run(&self, program: &str, args: &[String]) -> Result<(), String> {
        let out = std::process::Command::new(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!("{program} failed ({}): {}", out.status, err.trim().lines().last().unwrap_or("")))
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    NoTarget,
    Unreachable,
    Pushed { db: bool, topics: bool },
}

fn safe(s: &str, extra: &[char]) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(&c))
}

pub fn parse_target(text: &str) -> Result<Target, String> {
    let t: Target = serde_json::from_str(text).map_err(|e| format!("mirror.json: {e}"))?;
    if !safe(&t.host, &['.', '-', '_', '@']) || t.host.starts_with('-') {
        return Err("mirror.json: bad host".into());
    }
    if !t.path.starts_with('/') || !safe(&t.path, &['/', '.', '-', '_']) || t.path.contains("..") {
        return Err("mirror.json: path must be absolute and plain".into());
    }
    Ok(t)
}

pub fn load_target(path: &Path) -> Result<Option<Target>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_target(&text).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn part(path: &Path) -> String {
    match std::fs::metadata(path).and_then(|m| Ok((unix_parts(m.modified()?), m.len()))) {
        Ok(((secs, nanos), len)) => format!("{secs}.{nanos}:{len}"),
        Err(_) => "-".into(),
    }
}

pub fn fingerprint(db: &Path) -> String {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    format!("{}|{}", part(db), part(Path::new(&wal)))
}

pub const MAX_AGE_MS: i64 = 30 * 60 * 1000;

pub fn state_line(fp: &str, now_ms: i64) -> String {
    format!("{fp}\n{now_ms}")
}

pub fn should_push(saved: Option<&str>, now_fp: &str, now_ms: i64, force: bool) -> bool {
    if force {
        return true;
    }
    let Some(saved) = saved else { return true };
    let mut lines = saved.lines();
    let fp = lines.next().unwrap_or("");
    let Some(at) = lines.next().and_then(|l| l.trim().parse::<i64>().ok()) else { return true };
    fp != now_fp || now_ms - at >= MAX_AGE_MS
}

pub fn ssh_args(target: &Target, command: &str) -> Vec<String> {
    ["-o", "BatchMode=yes", "-o", "ConnectTimeout=15", &target.host, command].iter().map(|s| s.to_string()).collect()
}

/// ssh found no way to the host (away from home, host down); a refused key or a changed host key is not one of these.
pub fn no_answer(error: &str) -> bool {
    ["ssh: connect to host ", "ssh: Could not resolve hostname "].iter().any(|m| error.contains(m))
}

pub fn prepare_command(target: &Target) -> String {
    let p = &target.path;
    format!("mkdir -p {p}/topics && (cp -f {p}/{DB_LIVE} {p}/{DB_NEXT} 2>/dev/null || true)")
}

pub fn swap_command(target: &Target) -> String {
    let p = &target.path;
    format!("mv -f {p}/{DB_NEXT} {p}/{DB_LIVE}")
}

pub const CHMOD: &str = "--chmod=F600,D700";

pub fn db_rsync_args(snapshot: &Path, target: &Target) -> Vec<String> {
    ["-a", "--inplace", CHMOD, "-e", "ssh -o BatchMode=yes -o ConnectTimeout=15", &snapshot.to_string_lossy(), &format!("{}:{}/{DB_NEXT}", target.host, target.path)].iter().map(|s| s.to_string()).collect()
}

pub fn topics_rsync_args(topics: &Path, target: &Target, private: &[i64]) -> Vec<String> {
    let mut src = topics.to_string_lossy().into_owned();
    if !src.ends_with('/') {
        src.push('/');
    }
    let mut args: Vec<String> = ["-rt", "--perms", CHMOD, "--delete", "--delete-excluded", "--no-links", "-e", "ssh -o BatchMode=yes -o ConnectTimeout=15"].iter().map(|s| s.to_string()).collect();
    for id in private {
        args.push(format!("--exclude=/{id}/"));
    }
    for rule in ["--include=/*/", "--include=/*/in/", "--include=/*/in/**", "--include=/*/out/", "--include=/*/out/**", "--exclude=*"] {
        args.push(rule.into());
    }
    args.push(src);
    args.push(format!("{}:{}/topics/", target.host, target.path));
    args
}

fn read_state(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn write_state(path: &Path, value: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, value).map_err(|e| format!("{}: {e}", path.display()))
}

async fn push_db(config: &Config, target: &Target, runner: &dyn Runner) -> Result<String, String> {
    std::fs::create_dir_all(&config.mirror_tmp_dir).map_err(|e| format!("{}: {e}", config.mirror_tmp_dir.display()))?;
    let snapshot: PathBuf = config.mirror_tmp_dir.join("nier.db.push");
    let _ = std::fs::remove_file(&snapshot);
    let result = async {
        crate::db::vacuum_into(&config.db_path, &snapshot).await.map_err(|e| format!("snapshot failed: {e}"))?;
        crate::db::scrub_for_mirror(&snapshot, crate::services::redact::MARK).await.map_err(|e| format!("scrubbing the snapshot failed: {e}"))?;
        let settled = fingerprint(&config.db_path);
        runner.run("ssh", &ssh_args(target, &prepare_command(target)))?;
        runner.run("rsync", &db_rsync_args(&snapshot, target))?;
        runner.run("ssh", &ssh_args(target, &swap_command(target)))?;
        Ok(settled)
    }
    .await;
    let _ = std::fs::remove_file(&snapshot);
    result
}

pub async fn push(config: &Config, runner: &dyn Runner, force: bool) -> Result<Outcome, String> {
    let Some(target) = load_target(&config.mirror_config_path)? else { return Ok(Outcome::NoTarget) };
    if cfg!(windows) {
        return Err("mirror push is not available in Nier on Windows yet".into());
    }
    if let Err(e) = runner.run("ssh", &ssh_args(&target, "true")) {
        return if no_answer(&e) { Ok(Outcome::Unreachable) } else { Err(e) };
    }
    let now = fingerprint(&config.db_path);
    let at = crate::db::now_ms();
    let db = should_push(read_state(&config.mirror_state_path).as_deref(), &now, at, force);
    if db {
        let settled = push_db(config, &target, runner).await?;
        write_state(&config.mirror_state_path, &state_line(&settled, at))?;
    }
    let topics = config.topics_dir.is_dir();
    if topics {
        let private = crate::db::private_topic_ids(&config.db_path).await.map_err(|e| format!("reading private topics failed: {e}"))?;
        runner.run("rsync", &topics_rsync_args(&config.topics_dir, &target, &private))?;
    }
    Ok(Outcome::Pushed { db, topics })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<(String, Vec<String>)>>,
        fail_on: Option<&'static str>,
        says: &'static str,
    }

    impl Runner for Recorder {
        fn run(&self, program: &str, args: &[String]) -> Result<(), String> {
            self.calls.lock().unwrap().push((program.to_string(), args.to_vec()));
            if self.fail_on == Some(program) {
                return Err(format!("{program} failed: {}", self.says));
            }
            Ok(())
        }
    }

    fn target() -> Target {
        Target { host: "homeserver".into(), path: "/srv/nier-mirror".into() }
    }

    #[test]
    fn target_parsing_refuses_shell_characters_and_relative_paths() {
        assert_eq!(parse_target(r#"{"host":"homeserver","path":"/srv/nier-mirror"}"#).unwrap(), target());
        assert!(parse_target(r#"{"host":"a b","path":"/srv/x"}"#).is_err());
        assert!(parse_target(r#"{"host":"-oProxy","path":"/srv/x"}"#).is_err());
        assert!(parse_target(r#"{"host":"homeserver","path":"srv/x"}"#).is_err());
        assert!(parse_target(r#"{"host":"homeserver","path":"/srv/x; rm -rf /"}"#).is_err());
        assert!(parse_target(r#"{"host":"homeserver","path":"/srv/../etc"}"#).is_err());
        assert!(parse_target("nope").is_err());
    }

    #[test]
    fn a_missing_config_is_no_target() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_target(&dir.path().join("mirror.json")).unwrap(), None);
    }

    #[test]
    fn fingerprint_follows_the_database_and_its_wal() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("nier.db");
        std::fs::write(&db, "a").unwrap();
        let a = fingerprint(&db);
        assert_eq!(fingerprint(&db), a);
        std::fs::write(dir.path().join("nier.db-wal"), "wal").unwrap();
        assert_ne!(fingerprint(&db), a);
        let b = fingerprint(&db);
        std::fs::write(&db, "aa").unwrap();
        assert_ne!(fingerprint(&db), b);
    }

    #[test]
    fn should_push_only_when_changed_or_forced() {
        let saved = state_line("x", 1_000);
        assert!(should_push(None, "x", 2_000, false));
        assert!(!should_push(Some(&saved), "x", 2_000, false));
        assert!(should_push(Some(&saved), "y", 2_000, false));
        assert!(should_push(Some(&saved), "x", 2_000, true));
        assert!(should_push(Some(&saved), "x", 1_000 + MAX_AGE_MS, false));
        assert!(should_push(Some("x"), "x", 2_000, false));
    }

    #[test]
    fn argument_lists_send_the_snapshot_to_next_and_only_in_and_out_of_topics() {
        let t = target();
        let db = db_rsync_args(Path::new("/tmp/s.db"), &t);
        assert_eq!(&db[..3], ["-a", "--inplace", "--chmod=F600,D700"]);
        assert_eq!(db.last().unwrap(), "homeserver:/srv/nier-mirror/nier.db.next");
        assert!(db.contains(&"/tmp/s.db".to_string()));
        assert_eq!(prepare_command(&t), "mkdir -p /srv/nier-mirror/topics && (cp -f /srv/nier-mirror/nier.db /srv/nier-mirror/nier.db.next 2>/dev/null || true)");
        assert_eq!(swap_command(&t), "mv -f /srv/nier-mirror/nier.db.next /srv/nier-mirror/nier.db");
        let topics = topics_rsync_args(Path::new("/h/topics"), &t, &[]);
        assert!(topics.contains(&"--delete".to_string()));
        assert!(topics.contains(&"--perms".to_string()) && topics.contains(&"--chmod=F600,D700".to_string()));
        assert!(topics.contains(&"--exclude=*".to_string()));
        assert!(!topics.iter().any(|a| a.contains("pending") || a.contains("handoffs")));
        assert_eq!(topics[topics.len() - 2], "/h/topics/");
        assert_eq!(topics.last().unwrap(), "homeserver:/srv/nier-mirror/topics/");
        let i = topics.iter().position(|a| a == "--exclude=*").unwrap();
        assert!(topics[..i].iter().filter(|a| a.starts_with("--include=")).count() == 5);
        let hidden = topics_rsync_args(Path::new("/h/topics"), &t, &[7, 12]);
        let first_include = hidden.iter().position(|a| a.starts_with("--include=")).unwrap();
        assert_eq!(&hidden[first_include - 2..first_include], ["--exclude=/7/", "--exclude=/12/"]);
        assert!(hidden.contains(&"--delete-excluded".to_string()));
    }

    async fn fixture(dir: &Path) -> Config {
        let mut config = Config::for_dir(dir);
        std::fs::create_dir_all(config.topics_dir.join("1/out")).unwrap();
        std::fs::write(&config.mirror_config_path, r#"{"host":"fake-host","path":"/srv/m"}"#).unwrap();
        let pool = crate::db::connect(&config.db_path).await.unwrap();
        pool.close().await;
        config.docs_pull = false;
        config
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn push_snapshots_swaps_and_syncs_topics_then_skips_the_db_when_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let config = fixture(dir.path()).await;
        let rec = Recorder::default();
        assert_eq!(push(&config, &rec, false).await.unwrap(), Outcome::Pushed { db: true, topics: true });
        let calls = rec.calls.lock().unwrap().clone();
        let names: Vec<&str> = calls.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(names, ["ssh", "ssh", "rsync", "ssh", "rsync"]);
        assert!(calls[3].1.last().unwrap().starts_with("mv -f"));
        assert!(!config.mirror_tmp_dir.join("nier.db.push").exists());
        drop(calls);
        let again = Recorder::default();
        assert_eq!(push(&config, &again, false).await.unwrap(), Outcome::Pushed { db: false, topics: true });
        assert_eq!(again.calls.lock().unwrap().len(), 2);
        let forced = Recorder::default();
        assert_eq!(push(&config, &forced, true).await.unwrap(), Outcome::Pushed { db: true, topics: true });
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_transfer_keeps_the_state_so_the_next_run_retries_and_leaves_no_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let config = fixture(dir.path()).await;
        let rec = Recorder { fail_on: Some("rsync"), ..Default::default() };
        assert!(push(&config, &rec, false).await.is_err());
        assert!(!config.mirror_state_path.exists());
        assert!(!config.mirror_tmp_dir.join("nier.db.push").exists());
        let ok = Recorder::default();
        assert_eq!(push(&config, &ok, false).await.unwrap(), Outcome::Pushed { db: true, topics: true });
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_host_that_does_not_answer_is_skipped_and_a_refused_key_still_fails() {
        let dir = tempfile::tempdir().unwrap();
        let config = fixture(dir.path()).await;
        for says in ["ssh: connect to host homeserver port 22: No route to host", "ssh: Could not resolve hostname homeserver: Name or service not known"] {
            let away = Recorder { fail_on: Some("ssh"), says, ..Default::default() };
            assert_eq!(push(&config, &away, false).await.unwrap(), Outcome::Unreachable);
            assert_eq!(away.calls.lock().unwrap().len(), 1);
            assert!(!config.mirror_state_path.exists());
        }
        let refused = Recorder { fail_on: Some("ssh"), says: "user@homeserver: Permission denied (publickey).", ..Default::default() };
        assert!(push(&config, &refused, false).await.is_err());
    }

    #[tokio::test]
    async fn without_a_target_nothing_runs() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::for_dir(dir.path());
        let rec = Recorder::default();
        assert_eq!(push(&config, &rec, false).await.unwrap(), Outcome::NoTarget);
        assert!(rec.calls.lock().unwrap().is_empty());
    }
}
