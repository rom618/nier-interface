use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const KEY: &str = "hasTrustDialogAccepted";
const REREADS: usize = 3;
const REREAD_GAP: Duration = Duration::from_millis(100);

pub const HINT: &str = "quit every claude process, then run `nier migrate trust`";

pub fn folders(c: &crate::config::Config) -> [&PathBuf; 3] {
    [&c.topics_dir, &c.scratch_dir, &c.repos_dir]
}

pub fn is_trusted(doc: &Value, folder: &str) -> bool {
    doc.get("projects").and_then(|p| p.get(folder)).and_then(|p| p.get(KEY)).and_then(Value::as_bool) == Some(true)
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
    let Some(p) = crate::engine::profile_of(engine).filter(|p| p.trust_dialog) else { return Ok(()) };
    let path = state.config.claude_json_path.clone();
    let dirs: Vec<PathBuf> = folders(&state.config).into_iter().filter(|d| d.exists()).cloned().collect();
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
    fn read_of_a_missing_file_is_an_empty_object() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read(&d.path().join("none.json")).unwrap(), serde_json::json!({}));
    }
}
