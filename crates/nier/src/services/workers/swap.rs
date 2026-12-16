use super::projection::{self, DbState};
use crate::AppState;
use crate::db::{now_ms, pending as pending_q, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bootstrap::{self};
use crate::services::bugs::{self, BugKind};
use crate::services::conversation::{self, Append};
use serde_json::json;
use std::sync::Arc;
use super::*;

#[derive(Debug)]
pub enum SwapError {
    Busy(&'static str),
    NoSummary,
    Failed(ServiceError),
}

impl std::fmt::Display for SwapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SwapError::Busy(why) => f.write_str(why),
            SwapError::NoSummary => f.write_str("the agent did not write its summary"),
            SwapError::Failed(e) => e.fmt(f),
        }
    }
}

impl From<crate::db::DbError> for SwapError {
    fn from(e: crate::db::DbError) -> Self {
        SwapError::Failed(e.into())
    }
}

impl From<SwapError> for ServiceError {
    fn from(e: SwapError) -> Self {
        match e {
            SwapError::Failed(e) => e,
            refused => ServiceError::Conflict(refused.to_string()),
        }
    }
}

pub async fn swap(state: &AppState, running: &Arc<Running>) -> Result<(), SwapError> {
    swap_to(state, running, None).await
}

pub(super) async fn swap_folder(state: &AppState, running: &Running) -> Result<Option<std::path::PathBuf>, SwapError> {
    if pending_q::count_open_for_thread(&state.pool, running.thread_id).await? > 0 {
        return Err(SwapError::Busy("the agent waits for an answer; answer it first"));
    }
    let Some(thread) = topics_q::get_thread(&state.pool, running.thread_id).await? else { return Ok(None) };
    Ok(topics_q::get_topic(&state.pool, thread.topic_id).await?.map(|t| std::path::PathBuf::from(t.folder)))
}

pub async fn swap_to(state: &AppState, running: &Arc<Running>, engine: Option<&str>) -> Result<(), SwapError> {
    if background_agents_run(state, running).await {
        return Err(SwapError::Busy("background agents are still running; try again when they finish"));
    }
    if let Some(why) = running.apply(WorkerEvent::SwapBegin, now_ms()).refused {
        return Err(SwapError::Busy(why));
    }
    let folder = match swap_folder(state, running).await {
        Ok(folder) => folder,
        Err(e) => {
            abort_swap(state, running);
            return Err(e);
        }
    };
    if let Err(e) = projection::project(&state.pool, running.worker_id, DbState::Stopping).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("stopping state write failed during swap of thread {}: {e}", running.thread_id)).await;
        abort_swap(state, running);
        return Err(e.into());
    }
    broadcast_state(state, running.thread_id, "stopping");
    let written = match folder {
        Some(folder) => {
            let path = bootstrap::thread_handoff_dir(&folder, running.thread_id).join(format!("handoff-{}.md", now_ms()));
            state.engine.request_handoff(&running.handle, &path).await.map_err(|e| e.to_string())
        }
        None => Err("its topic folder was not found".to_string()),
    };
    if let Err(why) = written {
        bugs::report(state, BugKind::BootstrapNoHandoff, None, &format!("swap of thread {} kept its worker: no handoff file ({why})", running.thread_id)).await;
        abort_swap(state, running);
        restore_warm(state, running).await;
        broadcast_state(state, running.thread_id, "warm");
        return Err(SwapError::NoSummary);
    }
    if let Some(engine) = engine
        && let Err(e) = topics_q::set_thread_engine(&state.pool, running.thread_id, engine, now_ms()).await
    {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("engine write failed during swap of thread {}: {e}", running.thread_id)).await;
        abort_swap(state, running);
        restore_warm(state, running).await;
        broadcast_state(state, running.thread_id, "warm");
        return Err(e.into());
    }
    let _ = state.engine.stop(&running.handle).await;
    mark_dead(state, running, "cold").await;
    Ok(())
}

fn abort_swap(state: &AppState, running: &Running) {
    running.apply(WorkerEvent::SwapAborted, now_ms());
    state.workers.notify_changed();
}

async fn restore_warm(state: &AppState, running: &Running) {
    if let Err(e) = projection::project(&state.pool, running.worker_id, DbState::Warm).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("warm state write failed after an aborted swap of thread {}: {e}", running.thread_id)).await;
    }
}

pub const SWAP_TEXT: &str = "Restarted from a summary";

pub(super) async fn mark_swap(state: &AppState, running: &Running) {
    let context = crate::services::live::context_tokens(state, running).await;
    let session = running.read(|s| s.session_id.clone());
    let tokens = (context > 0).then_some(context);
    let body = json!({"kind": "swap", "text": SWAP_TEXT, "session_id": session, "context_tokens": tokens, "engine": running.engine});
    if let Err(e) = conversation::append(state, Append { thread_id: running.thread_id, kind: "marker", role: "system", body, internal: false, source_uuid: None, ts: None }).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("swap marker write failed: {e}")).await;
    }
}

pub async fn retire_thread(state: &AppState, thread_id: i64) {
    if let Err(e) = stop_thread(state, thread_id).await {
        tracing::warn!(error = %e, thread_id, "the worker was not retired");
    }
}

pub async fn stop_thread(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    match state.workers.get(thread_id) {
        Some(running) => Ok(swap(state, &running).await?),
        None => Ok(()),
    }
}

pub fn not_stopped(who: &str, e: ServiceError) -> ServiceError {
    match e {
        ServiceError::Conflict(why) => ServiceError::Conflict(format!("{who} could not be stopped: {why}")),
        e => e,
    }
}
