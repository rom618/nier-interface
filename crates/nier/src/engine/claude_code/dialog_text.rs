use super::ask;
use super::tmux::{self, TmuxRunner};
use crate::engine::{EngineError, EngineResult};

const HISTORY_LINES: u32 = 1000;

pub(super) async fn read(runner: &dyn TmuxRunner, name: &str) -> EngineResult<Option<String>> {
    let out = runner.run(tmux::capture_history(name, HISTORY_LINES), None).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))?;
    if !out.success {
        return Err(EngineError::Failed("tmux: capture-pane failed".into()));
    }
    Ok(ask::dialog_shown(&out.stdout).then(|| ask::text_above_dialog(&out.stdout).unwrap_or_default()))
}
