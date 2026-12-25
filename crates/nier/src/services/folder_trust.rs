use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;
use crate::platform::files;
use crate::services::procs::{ProcFs, ProcessLister, claude_processes};
use crate::util::winpath;

pub const KEY: &str = "hasTrustDialogAccepted";
const REREADS: usize = 3;
const REREAD_GAP: Duration = Duration::from_millis(100);
const ATTEMPTS: usize = 3;
const REPOS_VERIFY_WAIT: Duration = Duration::from_millis(500);

pub const HINT: &str = "quit every claude process, then run `nier migrate trust`";

pub fn folders(c: &crate::config::Config) -> [&PathBuf; 3] {
    [&c.topics_dir, &c.scratch_dir, &c.repos_dir]
}

pub fn required(c: &crate::config::Config) -> [&PathBuf; 2] {
    [&c.topics_dir, &c.scratch_dir]
}

/// Claude Code looks a Windows folder up as `C:/x`, in the case of the folder: a key in another case does not keep its dialog away.
fn same_key(key: &str, folder: &str) -> bool {
    if cfg!(windows) || winpath::is_windows(folder) { winpath::forward(key).trim_end_matches('/') == winpath::forward(folder).trim_end_matches('/') } else { key == folder }
}

pub fn is_trusted(doc: &Value, folder: &str) -> bool {
    let trusted = |entry: &Value| entry.get(KEY).and_then(Value::as_bool) == Some(true);
    doc.get("projects").and_then(Value::as_object).is_some_and(|all| all.iter().any(|(key, entry)| same_key(key, folder) && trusted(entry)))
}

pub(crate) fn read(path: &Path) -> ServiceResult<Value> {
    let mut rereads = 0;
    loop {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Object(Map::new())),
            Err(e) => return Err(ServiceError::Conflict(format!("cannot read {}: {e}", path.display()))),
        };
        match serde_json::from_str(&text) {
            Ok(v) => return Ok(v),
            Err(_) if rereads < REREADS => {
                rereads += 1;
                std::thread::sleep(REREAD_GAP);
            }
            Err(e) => return Err(ServiceError::Conflict(format!("{} is not valid JSON: {e}", path.display()))),
        }
    }
}

pub(crate) fn covered(doc: &Value, folder: &Path) -> bool {
    let normal: PathBuf = folder.components().collect();
    normal.ancestors().any(|a| is_trusted(doc, &a.to_string_lossy()))
}

pub fn missing(path: &Path, folders: &[&PathBuf]) -> ServiceResult<Vec<String>> {
    let doc = read(path)?;
    Ok(folders.iter().filter(|f| !covered(&doc, f)).map(|f| f.to_string_lossy().into_owned()).collect())
}

pub fn blocked_message(label: &str, missing: &[String]) -> String {
    format!("{label} does not trust {}; {HINT}", missing.join(", "))
}

pub async fn check_worker_start(state: &AppState, engine: &str) -> ServiceResult<()> {
    // Every worker start comes through here, also of a thread brought from a Linux Nier.
    crate::services::topic_ops::check_offered(&state.config, engine)?;
    let Some(p) = crate::engine::profile_of(engine).filter(|p| p.trust_dialog) else { return Ok(()) };
    let path = state.config.claude_json_path.clone();
    let dirs: Vec<PathBuf> = required(&state.config).into_iter().filter(|d| d.exists()).cloned().collect();
    let checked = tokio::task::spawn_blocking(move || missing(&path, &dirs.iter().collect::<Vec<_>>()))
        .await
        .map_err(|e| ServiceError::Internal(e.to_string()))?;
    let msg = match checked {
        Ok(m) if m.is_empty() => return Ok(()),
        Ok(m) => blocked_message(p.label, &m),
        Err(e) => {
            bugs::report(state, BugKind::WorkerStartBlocked, Some("trust"), &e.to_string()).await;
            return Err(e);
        }
    };
    bugs::report(state, BugKind::WorkerStartBlocked, Some("trust"), &msg).await;
    Err(ServiceError::Conflict(msg))
}

pub fn add_trust(doc: &mut Value, folder: &str) -> ServiceResult<()> {
    let root = doc.as_object_mut().ok_or_else(|| ServiceError::Conflict("claude.json is not an object".into()))?;
    let projects = root.entry("projects").or_insert_with(|| Value::Object(Map::new()));
    let projects = projects.as_object_mut().ok_or_else(|| ServiceError::Conflict("claude.json projects is not an object".into()))?;
    let keys = if winpath::drive(folder).is_some() { vec![winpath::backward(folder), winpath::forward(folder)] } else { vec![folder.to_string()] };
    for key in keys {
        let entry = projects.entry(key).or_insert_with(|| Value::Object(Map::new()));
        let entry = entry.as_object_mut().ok_or_else(|| ServiceError::Conflict("claude.json project entry is not an object".into()))?;
        entry.insert(KEY.to_string(), Value::Bool(true));
    }
    Ok(())
}

fn write_atomic(path: &Path, doc: &Value) -> ServiceResult<()> {
    let tmp = path.with_extension("json.nier-tmp");
    let io = |e: std::io::Error| ServiceError::Internal(format!("write {}: {e}", path.display()));
    let text = serde_json::to_string_pretty(doc).map_err(|e| ServiceError::Internal(e.to_string()))?;
    match std::fs::metadata(path) {
        Ok(meta) => {
            std::fs::write(&tmp, text).map_err(io)?;
            std::fs::set_permissions(&tmp, meta.permissions()).map_err(io)?;
        }
        Err(_) => files::write_private(&tmp, text.as_bytes()).map_err(io)?,
    }
    std::fs::rename(&tmp, path).map_err(io)
}

pub enum Outcome {
    Already,
    WouldAdd,
    Added,
}

pub fn ensure(path: &Path, folder: &str, dry_run: bool, verify_wait: Duration) -> ServiceResult<Outcome> {
    let mut doc = read(path)?;
    if covered(&doc, Path::new(folder)) {
        return Ok(Outcome::Already);
    }
    if dry_run {
        return Ok(Outcome::WouldAdd);
    }
    for _ in 0..ATTEMPTS {
        add_trust(&mut doc, folder)?;
        write_atomic(path, &doc)?;
        std::thread::sleep(verify_wait);
        doc = read(path)?;
        if is_trusted(&doc, folder) {
            return Ok(Outcome::Added);
        }
    }
    Err(ServiceError::Conflict(format!("{} lost the trust key {ATTEMPTS} times (another process rewrites it); run `nier migrate trust` again", path.display())))
}

pub enum Repos {
    Trusted,
    TrustedNow,
    Untrusted(String),
}

pub fn ensure_repos(claude_json: &Path, repos: &Path, procs: &dyn ProcessLister, own_pid: u32, verify_wait: Duration) -> Repos {
    if let Err(e) = std::fs::create_dir_all(repos) {
        return Repos::Untrusted(format!("cannot create {}: {e}", repos.display()));
    }
    match read(claude_json) {
        Ok(doc) if covered(&doc, repos) => return Repos::Trusted,
        Ok(_) => {}
        Err(e) => return Repos::Untrusted(e.to_string()),
    }
    let running = claude_processes(&procs.processes(), own_pid);
    if !running.is_empty() {
        return Repos::Untrusted(format!("{} is not trusted and {} claude process(es) are running, so Nier cannot add it safely; workers start without it until {HINT}", repos.display(), running.len()));
    }
    match ensure(claude_json, &repos.to_string_lossy(), false, verify_wait) {
        Ok(_) => Repos::TrustedNow,
        Err(e) => Repos::Untrusted(e.to_string()),
    }
}

pub async fn repos_for_worker(state: &AppState, engine: &str) -> Option<PathBuf> {
    let repos = state.config.repos_dir.clone();
    if crate::engine::profile_of(engine).filter(|p| p.trust_dialog).is_none() {
        if let Err(e) = std::fs::create_dir_all(&repos) {
            tracing::warn!(error = %e, "shared repos folder not created before worker start");
            return None;
        }
        return Some(repos);
    }
    let path = state.config.claude_json_path.clone();
    let dir = repos.clone();
    let outcome = tokio::task::spawn_blocking(move || ensure_repos(&path, &dir, &ProcFs, std::process::id(), REPOS_VERIFY_WAIT)).await;
    match outcome {
        Ok(Repos::Trusted) => Some(repos),
        Ok(Repos::TrustedNow) => {
            tracing::info!(folder = %repos.display(), "trusted the shared repos folder for Claude Code workers");
            Some(repos)
        }
        Ok(Repos::Untrusted(msg)) => {
            bugs::report(state, BugKind::ReposUntrusted, None, &msg).await;
            None
        }
        Err(e) => {
            tracing::warn!(error = %e, "repos trust task failed");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_lists_only_folders_without_trust_on_themselves_or_a_parent() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("c.json");
        std::fs::write(&f, r#"{"projects":{"/a":{"hasTrustDialogAccepted":true},"/p":{"hasTrustDialogAccepted":true}}}"#).unwrap();
        assert_eq!(missing(&f, &[&PathBuf::from("/a"), &PathBuf::from("/b"), &PathBuf::from("/p/q/r")]).unwrap(), vec!["/b"]);
    }

    #[test]
    fn a_trailing_slash_does_not_hide_a_trusted_parent() {
        let doc = serde_json::json!({"projects":{"/a":{"hasTrustDialogAccepted":true}}});
        assert!(covered(&doc, Path::new("/a/b/")));
        assert!(covered(&doc, Path::new("/a/")));
    }

    #[test]
    fn a_windows_key_in_another_case_is_not_trust() {
        let trusted = |key: &str| is_trusted(&serde_json::json!({"projects": {key: {KEY: true}}}), r"C:\probe\a");
        assert!(trusted("C:/probe/a") && trusted("C:/probe/a/") && trusted(r"C:\probe\a"));
        assert!(!trusted("C:/PROBE/A") && !trusted("c:/probe/a") && !trusted("C:/probe/ab"));
    }

    struct Procs(Vec<&'static str>);
    impl ProcessLister for Procs {
        fn processes(&self) -> Vec<crate::services::procs::ProcInfo> {
            self.0.iter().enumerate().map(|(i, c)| crate::services::procs::ProcInfo { pid: i as u32 + 10, comm: (*c).into(), cwd: "/".into() }).collect()
        }
        fn tmux_sessions(&self) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn repos_already_covered_by_a_parent_is_used_as_is() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("c.json");
        std::fs::write(&f, serde_json::json!({"projects": {d.path().to_string_lossy(): {KEY: true}}}).to_string()).unwrap();
        let repos = d.path().join("repos");
        assert!(matches!(ensure_repos(&f, &repos, &Procs(vec!["claude"]), 1, Duration::ZERO), Repos::Trusted));
        assert!(repos.is_dir());
    }

    #[test]
    fn repos_is_trusted_when_no_claude_runs_and_left_alone_when_one_does() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("c.json");
        std::fs::write(&f, r#"{"projects":{}}"#).unwrap();
        let repos = d.path().join("repos");
        assert!(matches!(ensure_repos(&f, &repos, &Procs(vec!["claude", "bash"]), 1, Duration::ZERO), Repos::Untrusted(m) if m.contains("1 claude process")));
        assert!(!is_trusted(&read(&f).unwrap(), &repos.to_string_lossy()));
        assert!(matches!(ensure_repos(&f, &repos, &Procs(vec!["bash"]), 1, Duration::ZERO), Repos::TrustedNow));
        assert!(is_trusted(&read(&f).unwrap(), &repos.to_string_lossy()));
    }

    #[test]
    fn read_of_a_missing_file_is_an_empty_object() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read(&d.path().join("none.json")).unwrap(), serde_json::json!({}));
    }
}
