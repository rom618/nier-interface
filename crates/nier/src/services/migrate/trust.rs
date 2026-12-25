use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
pub use crate::services::folder_trust::{Outcome, add_trust, ensure};
use crate::services::folder_trust;
use std::path::Path;
use std::time::Duration;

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

pub async fn at_start(state: &AppState, procs: &dyn super::preflight::ProcessLister, verify_wait: Duration) {
    let path = state.config.claude_json_path.clone();
    let dirs: Vec<std::path::PathBuf> = folder_trust::folders(&state.config).into_iter().cloned().collect();
    let checked = tokio::task::spawn_blocking(move || folder_trust::missing(&path, &dirs.iter().collect::<Vec<_>>())).await;
    let missing = match checked {
        Ok(Ok(m)) if m.is_empty() => return,
        Ok(Ok(m)) => m,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "trust check at start failed");
            return;
        }
        Err(e) => {
            tracing::warn!(error = %e, "trust check task failed");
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
            let labels = crate::engine::profile::profiles().iter().filter(|p| p.trust_dialog).map(|p| p.label).collect::<Vec<_>>().join(", ");
            bugs::report(state, BugKind::WorkerStartBlocked, Some("trust"), &folder_trust::blocked_message(&labels, &missing)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::folder_trust::is_trusted;
    use serde_json::Value;

    #[test]
    fn adds_the_key_keeping_order_and_other_keys() {
        let mut doc: Value = serde_json::from_str(r#"{"zeta":1,"projects":{"/b":{"x":1},"/a":{"hasTrustDialogAccepted":false,"k":2}},"alpha":[1,2]}"#).unwrap();
        add_trust(&mut doc, "/t").unwrap();
        add_trust(&mut doc, "/a").unwrap();
        assert_eq!(serde_json::to_string(&doc).unwrap(), r#"{"zeta":1,"projects":{"/b":{"x":1},"/a":{"hasTrustDialogAccepted":true,"k":2},"/t":{"hasTrustDialogAccepted":true}},"alpha":[1,2]}"#);
        assert!(is_trusted(&doc, "/t") && !is_trusted(&doc, "/b"));
    }

    #[cfg_attr(windows, ignore = "until step D1")]
    #[test]
    fn ensure_is_idempotent_and_dry_run_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("c.json");
        std::fs::write(&p, r#"{"a":1,"projects":{}}"#).unwrap();
        assert!(matches!(ensure(&p, "/t", true, Duration::ZERO).unwrap(), Outcome::WouldAdd));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), r#"{"a":1,"projects":{}}"#);
        assert!(matches!(ensure(&p, "/t", false, Duration::ZERO).unwrap(), Outcome::Added));
        assert!(matches!(ensure(&p, "/t", false, Duration::ZERO).unwrap(), Outcome::Already));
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

    #[cfg_attr(windows, ignore = "until step D1")]
    #[test]
    fn ensure_accepts_a_trusted_parent_without_writing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("c.json");
        let text = r#"{"projects":{"/home":{"hasTrustDialogAccepted":true}}}"#;
        std::fs::write(&p, text).unwrap();
        assert!(matches!(ensure(&p, "/home/x/repos", false, Duration::ZERO).unwrap(), Outcome::Already));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
    }
}
