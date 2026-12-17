use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const KEY: &str = "hasTrustDialogAccepted";
const ATTEMPTS: usize = 3;

pub const HINT: &str = "quit every claude process, then run `nier migrate trust`";

pub fn folders(c: &crate::config::Config) -> [&std::path::PathBuf; 3] {
    [&c.topics_dir, &c.scratch_dir, &c.repos_dir]
}

pub fn is_trusted(doc: &Value, folder: &str) -> bool {
    doc.get("projects").and_then(|p| p.get(folder)).and_then(|p| p.get(KEY)).and_then(Value::as_bool) == Some(true)
}

pub fn add_trust(doc: &mut Value, folder: &str) -> ServiceResult<()> {
    let root = doc.as_object_mut().ok_or_else(|| ServiceError::Conflict("claude.json is not an object".into()))?;
    let projects = root.entry("projects").or_insert_with(|| Value::Object(Map::new()));
    let projects = projects.as_object_mut().ok_or_else(|| ServiceError::Conflict("claude.json projects is not an object".into()))?;
    let entry = projects.entry(folder).or_insert_with(|| Value::Object(Map::new()));
    let entry = entry.as_object_mut().ok_or_else(|| ServiceError::Conflict("claude.json project entry is not an object".into()))?;
    entry.insert(KEY.to_string(), Value::Bool(true));
    Ok(())
}

fn read(path: &Path) -> ServiceResult<Value> {
    let text = std::fs::read_to_string(path).map_err(|e| ServiceError::Conflict(format!("cannot read {}: {e}", path.display())))?;
    serde_json::from_str(&text).map_err(|e| ServiceError::Conflict(format!("{} is not valid JSON: {e}", path.display())))
}

fn write_atomic(path: &Path, doc: &Value) -> ServiceResult<()> {
    let tmp = path.with_extension("json.nier-tmp");
    let io = |e: std::io::Error| ServiceError::Internal(format!("write {}: {e}", path.display()));
    let text = serde_json::to_string_pretty(doc).map_err(|e| ServiceError::Internal(e.to_string()))?;
    std::fs::write(&tmp, text).map_err(io)?;
    if let Ok(meta) = std::fs::metadata(path) {
        std::fs::set_permissions(&tmp, meta.permissions()).map_err(io)?;
    }
    std::fs::rename(&tmp, path).map_err(io)
}

pub fn backup(path: &Path, now: i64) -> ServiceResult<std::path::PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let copy = path.with_file_name(format!("{name}.before-nier-{now}"));
    let io = |e: std::io::Error| ServiceError::Internal(format!("backup {}: {e}", copy.display()));
    let mut src = std::fs::File::open(path).map_err(io)?;
    let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).open(&copy).map_err(io)?;
    dst.set_permissions(src.metadata().map_err(io)?.permissions()).map_err(io)?;
    std::io::copy(&mut src, &mut dst).map_err(io)?;
    dst.sync_all().map_err(io)?;
    Ok(copy)
}

pub enum Outcome {
    Already,
    WouldAdd,
    Added,
}

pub fn ensure(path: &Path, folder: &str, dry_run: bool, verify_wait: Duration) -> ServiceResult<Outcome> {
    let mut doc = read(path)?;
    if is_trusted(&doc, folder) {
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

fn covered(doc: &Value, folder: &Path) -> bool {
    folder.ancestors().any(|a| is_trusted(doc, &a.to_string_lossy()))
}

pub fn missing(path: &Path, folders: &[&PathBuf]) -> ServiceResult<Vec<String>> {
    let doc = read(path)?;
    Ok(folders.iter().filter(|f| !covered(&doc, f)).map(|f| f.to_string_lossy().into_owned()).collect())
}

pub async fn check_worker_start(state: &AppState, engine: &str) -> ServiceResult<()> {
    if engine != "claude-code" {
        return Ok(());
    }
    let missing = missing(&state.config.claude_json_path, &folders(&state.config))?;
    if missing.is_empty() {
        return Ok(());
    }
    let msg = format!("Claude Code does not trust {}; {HINT}", missing.join(", "));
    bugs::report(state, BugKind::WorkerStartBlocked, Some("trust"), &msg).await;
    Err(ServiceError::Conflict(msg))
}

pub async fn at_start(state: &AppState, procs: &dyn super::preflight::ProcessLister, verify_wait: Duration) {
    let missing = match missing(&state.config.claude_json_path, &folders(&state.config)) {
        Ok(m) if m.is_empty() => return,
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(error = %e, "trust check at start failed");
            return;
        }
    };
    let mut opts = super::Opts::new(false);
    opts.verify_wait = verify_wait;
    opts.echo = false;
    match tokio::task::block_in_place(|| super::trust_only(state, procs, &opts)) {
        Ok(r) if r.ok => r.lines.iter().for_each(|l| tracing::info!("{l}")),
        other => {
            match other {
                Ok(r) => r.lines.iter().for_each(|l| tracing::warn!("{l}")),
                Err(e) => tracing::warn!(error = %e, "trust write at start failed"),
            }
            bugs::report(state, BugKind::WorkerStartBlocked, Some("trust"), &format!("Claude Code does not trust {}; {HINT}", missing.join(", "))).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_the_key_keeping_order_and_other_keys() {
        let mut doc: Value = serde_json::from_str(r#"{"zeta":1,"projects":{"/b":{"x":1},"/a":{"hasTrustDialogAccepted":false,"k":2}},"alpha":[1,2]}"#).unwrap();
        add_trust(&mut doc, "/t").unwrap();
        add_trust(&mut doc, "/a").unwrap();
        assert_eq!(serde_json::to_string(&doc).unwrap(), r#"{"zeta":1,"projects":{"/b":{"x":1},"/a":{"hasTrustDialogAccepted":true,"k":2},"/t":{"hasTrustDialogAccepted":true}},"alpha":[1,2]}"#);
        assert!(is_trusted(&doc, "/t") && !is_trusted(&doc, "/b"));
    }

    #[test]
    fn ensure_is_idempotent_and_dry_run_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("c.json");
        std::fs::write(&p, r#"{"a":1,"projects":{}}"#).unwrap();
        assert!(matches!(ensure(&p, "/t", true, Duration::ZERO).unwrap(), Outcome::WouldAdd));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), r#"{"a":1,"projects":{}}"#);
        assert!(matches!(ensure(&p, "/t", false, Duration::ZERO).unwrap(), Outcome::Added));
        assert!(matches!(ensure(&p, "/t", false, Duration::ZERO).unwrap(), Outcome::Already));
        assert!(ensure(&d.path().join("missing.json"), "/t", false, Duration::ZERO).is_err());
    }

    #[test]
    fn backup_copies_the_file_and_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(".claude.json");
        std::fs::write(&p, r#"{"a":1}"#).unwrap();
        let copy = backup(&p, 42).unwrap();
        assert_eq!(copy, d.path().join(".claude.json.before-nier-42"));
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), r#"{"a":1}"#);
        std::fs::write(&p, r#"{"a":2}"#).unwrap();
        assert!(backup(&p, 42).is_err());
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), r#"{"a":1}"#);
    }

    #[test]
    fn missing_lists_only_folders_without_trust_on_themselves_or_a_parent() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("c.json");
        std::fs::write(&f, r#"{"projects":{"/a":{"hasTrustDialogAccepted":true},"/p":{"hasTrustDialogAccepted":true}}}"#).unwrap();
        assert_eq!(missing(&f, &[&PathBuf::from("/a"), &PathBuf::from("/b"), &PathBuf::from("/p/q/r")]).unwrap(), vec!["/b"]);
    }
}
