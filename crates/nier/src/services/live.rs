use crate::AppState;
use crate::db::{events as events_q, pending as pending_q, topics::ThreadRow};
use crate::error::ServiceResult;
use serde::Serialize;
use std::collections::BTreeMap;
use utoipa::ToSchema;

pub async fn thread_live(state: &AppState, thread: &ThreadRow) -> ServiceResult<&'static str> {
    match thread.state.as_str() {
        "done" => return Ok("done"),
        "paused" => return Ok("paused"),
        _ => {}
    }
    if pending_q::count_open_for_thread(&state.pool, thread.id).await? > 0 || crate::services::items::blocking_open(state, thread.id).await? {
        return Ok("blocked_on_you");
    }
    if state.workers.get(thread.id).is_some_and(|r| r.status.lock().unwrap().working) {
        return Ok("working");
    }
    if events_q::last_text_kind(&state.pool, thread.id).await?.as_deref() == Some("assistant_text") {
        return Ok("your_turn");
    }
    Ok("idle")
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct WorkerSnapshot {
    pub state: String,
    pub turn: bool,
}

pub async fn snapshot(state: &AppState) -> ServiceResult<BTreeMap<i64, WorkerSnapshot>> {
    let mut out = BTreeMap::new();
    for running in state.workers.all() {
        let (working, stopping) = {
            let s = running.status.lock().unwrap();
            (s.working, s.stopping)
        };
        let label = if stopping { "stopping" } else if working { "working" } else { "warm" };
        let turn = events_q::last_text_kind(&state.pool, running.thread_id).await?.as_deref() == Some("assistant_text");
        out.insert(running.thread_id, WorkerSnapshot { state: label.into(), turn });
    }
    Ok(out)
}
