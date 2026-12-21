use crate::AppState;
use crate::db::events as events_q;
use crate::db::now_ms;
use crate::db::pending as q;
use crate::error::ServiceResult;
use crate::services::pending::{self, ASK_TOOL, WHY_ANSWERED_IN_TERMINAL};
use crate::services::ports::WorkerControl;
use crate::services::stream::StreamMsg;
use serde_json::{Value, json};

pub async fn adopt_open_dialogs(state: &AppState) -> ServiceResult<usize> {
    let mut adopted = 0;
    for running in state.workers.all() {
        adopted += usize::from(adopt_thread(state, running.thread_id).await?);
    }
    Ok(adopted)
}

pub async fn adopt_thread(state: &AppState, thread_id: i64) -> ServiceResult<bool> {
    let Some(running) = state.workers.get(thread_id) else { return Ok(false) };
    if !state.dialog_shown(thread_id).await || q::count_open_for_thread(&state.pool, thread_id).await? > 0 {
        return Ok(false);
    }
    let Some(call) = events_q::open_ask_call(&state.pool, thread_id).await? else { return Ok(false) };
    let Some(form) = pending::ask_form(&json!({"tool_name": ASK_TOOL, "tool_input": call["input"], "session_id": running.read(|s| s.session_id.clone())})) else { return Ok(false) };
    let id = q::insert(&state.pool, thread_id, Some(running.worker_id), "question", &form.to_string(), now_ms()).await?;
    q::set_hook_lost(&state.pool, id, true).await?;
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id, kind: "question".into(), open: true });
    tracing::info!(target: "applog", component = "pending", thread = thread_id, worker = running.worker_id, pending = id, "form adopted: dialog shown with no form");
    pending::mirror_pending(state, thread_id, id, "question", &form).await?;
    Ok(true)
}

pub async fn close_answered(state: &AppState, thread_id: i64, tool_use_id: &str) -> ServiceResult<()> {
    let kept: Vec<_> = q::list_open_for_thread(&state.pool, thread_id).await?.into_iter().filter(|r| r.hook_lost && r.kind == "question").collect();
    if kept.is_empty() {
        return Ok(());
    }
    let (Some(call), _) = events_q::tool_pair(&state.pool, thread_id, tool_use_id).await? else { return Ok(()) };
    let call: Value = serde_json::from_str(&call.body_json).unwrap_or(Value::Null);
    if call["name"] != ASK_TOOL {
        return Ok(());
    }
    for row in kept {
        let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
        if payload["questions"] == call["input"]["questions"] {
            pending::expire(state, row, WHY_ANSWERED_IN_TERMINAL).await?;
        }
    }
    Ok(())
}

pub fn spawn_restart_expiry(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(pending::HOOK_RECONNECT).await;
        if let Err(e) = pending::expire_unheld(&state).await {
            tracing::warn!(error = %e, "pending prompts no hook came back for were not expired");
        }
        if let Err(e) = adopt_open_dialogs(&state).await {
            tracing::warn!(error = %e, "question dialogs open with no form were not adopted");
        }
    })
}
