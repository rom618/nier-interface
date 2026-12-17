use crate::AppState;
use crate::db::agent as aq;
use crate::db::now_ms;
use crate::db::transcripts::TranscriptRow;
use crate::error::{ServiceError, ServiceResult};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct After {
    pub summary: String,
    pub touched: Vec<i64>,
    pub name: Option<String>,
    pub kind: Option<String>,
}

pub fn after_json(summary: &str, touched: Vec<i64>) -> ServiceResult<String> {
    serde_json::to_string(&After { summary: summary.into(), touched, name: None, kind: None }).map_err(|e| ServiceError::Internal(e.to_string()))
}

pub fn busy(state: &AppState, thread_id: i64) -> bool {
    state.workers.get(thread_id).is_some_and(|r| r.read(|s| s.working || !s.open_tools.is_empty() || s.stopping))
}

#[allow(clippy::too_many_arguments)]
pub async fn record_external<B: Serialize>(state: &AppState, topic_id: Option<i64>, action: &str, target: Option<&str>, before: &B, summary: &str, touched: Vec<i64>, actor: &str, proposal_id: Option<i64>) -> ServiceResult<i64> {
    let before_json = serde_json::to_string(before).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let after_json = after_json(summary, touched)?;
    Ok(aq::insert_applied(&state.pool, proposal_id, action, topic_id, target, &before_json, &after_json, actor, now_ms()).await?)
}

pub fn carry_handoff(from: &Path, to: &Path, thread_id: i64) {
    let (src, dst) = (crate::services::bootstrap::thread_handoff_dir(from, thread_id), crate::services::bootstrap::thread_handoff_dir(to, thread_id));
    if !src.is_dir() {
        return;
    }
    let moved = std::fs::create_dir_all(&dst).and_then(|_| {
        for entry in std::fs::read_dir(&src)? {
            let entry = entry?;
            std::fs::rename(entry.path(), dst.join(entry.file_name()))?;
        }
        std::fs::remove_dir(&src)
    });
    if let Err(e) = moved {
        tracing::warn!(error = %e, "handoffs of the thread were not moved to the new topic folder");
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RowSnap {
    pub id: i64,
    pub state: String,
    pub cull_reason: Option<String>,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub imported_offset: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Before {
    pub rows: Vec<RowSnap>,
}

pub fn snap(r: &TranscriptRow) -> RowSnap {
    RowSnap { id: r.id, state: r.state.clone(), cull_reason: r.cull_reason.clone(), topic_id: r.topic_id, thread_id: r.thread_id, imported_offset: r.imported_offset }
}

pub async fn record_mirror(state: &AppState, row: &TranscriptRow, culled: bool) -> ServiceResult<()> {
    let before = Before { rows: vec![snap(row)] };
    let (action, summary) = if culled {
        ("cull_session", format!("culled session {}: a mirror made by agent-resume", row.id))
    } else {
        ("trim_mirror", format!("session {}: the mirrored seed is dropped, only turns added after it stay", row.id))
    };
    crate::services::change_log::record_external(state, None, action, None, &before, &summary, vec![], "scan", None).await?;
    Ok(())
}
