use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const KEY: &str = "hasTrustDialogAccepted";

pub const HINT: &str = "quit every claude process, then run `nier migrate trust`";

pub fn folders(c: &crate::config::Config) -> [&PathBuf; 3] {
    [&c.topics_dir, &c.scratch_dir, &c.repos_dir]
}

pub fn is_trusted(doc: &Value, folder: &str) -> bool {
    doc.get("projects").and_then(|p| p.get(folder)).and_then(|p| p.get(KEY)).and_then(Value::as_bool) == Some(true)
}

pub(crate) fn read(path: &Path) -> ServiceResult<Value> {
    let text = std::fs::read_to_string(path).map_err(|e| ServiceError::Conflict(format!("cannot read {}: {e}", path.display())))?;
    serde_json::from_str(&text).map_err(|e| ServiceError::Conflict(format!("{} is not valid JSON: {e}", path.display())))
}

fn covered(doc: &Value, folder: &Path) -> bool {
    folder.ancestors().any(|a| is_trusted(doc, &a.to_string_lossy()))
}

pub fn missing(path: &Path, folders: &[&PathBuf]) -> ServiceResult<Vec<String>> {
    let doc = read(path)?;
    Ok(folders.iter().filter(|f| !covered(&doc, f)).map(|f| f.to_string_lossy().into_owned()).collect())
}

pub fn blocked_message(label: &str, missing: &[String]) -> String {
    format!("{label} does not trust {}; {HINT}", missing.join(", "))
}

pub async fn check_worker_start(state: &AppState, engine: &str) -> ServiceResult<()> {
    let Some(p) = crate::engine::profile_of(engine).filter(|p| p.trust_dialog) else { return Ok(()) };
    let missing = missing(&state.config.claude_json_path, &folders(&state.config))?;
    if missing.is_empty() {
        return Ok(());
    }
    let msg = blocked_message(p.label, &missing);
    bugs::report(state, BugKind::WorkerStartBlocked, Some("trust"), &msg).await;
    Err(ServiceError::Conflict(msg))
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
}
