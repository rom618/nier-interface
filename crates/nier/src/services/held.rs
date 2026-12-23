use crate::AppState;
use crate::db::held as q;
pub use crate::db::held::HeldRow;
use crate::db::topics::ThreadRow;
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugContext, BugKind};
use crate::services::conversation::EventView;
use crate::services::stream::StreamMsg;
use crate::services::ports::WorkerControl;

pub fn engine_holds(state: &AppState, engine: &str) -> bool {
    state.config.hold_engines.iter().any(|e| e == engine) || !state.engine.has(engine, "steer")
}

async fn waiting(state: &AppState, thread_id: i64) -> Result<Vec<q::HeldRow>, crate::db::DbError> {
    Ok(q::list(&state.pool, thread_id).await?.into_iter().filter(|r| !state.lanes.held_is_taken(r.id)).collect())
}

pub async fn publish(state: &AppState, thread_id: i64) {
    match waiting(state, thread_id).await {
        Ok(items) => state.bus.send(StreamMsg::Held { thread_id, items }),
        Err(e) => tracing::warn!(error = %e, thread_id, "held list not published"),
    }
}

pub async fn clear_held(state: &AppState, thread_id: i64, rows: &[q::HeldRow]) {
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    if let Err(e) = q::delete_ids(&state.pool, thread_id, &ids).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("sent held messages not cleared: {e}")).await;
    }
    state.lanes.untake_held(rows);
}

pub async fn list(state: &AppState, thread_id: i64) -> ServiceResult<Vec<q::HeldRow>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(waiting(state, thread_id).await?)
}

pub async fn should_hold(state: &AppState, thread: &ThreadRow) -> ServiceResult<bool> {
    if !engine_holds(state, &thread.engine) {
        return Ok(false);
    }
    let running_active = state.turn_active(thread.id);
    Ok(running_active || state.lanes.busy(thread.id))
}

pub async fn hold(state: &AppState, thread_id: i64, text: &str, client_id: Option<&str>) -> ServiceResult<i64> {
    let id = q::insert(&state.pool, thread_id, text, now_ms(), client_id).await?;
    publish(state, thread_id).await;
    Ok(id)
}

pub async fn take_back(state: &AppState, thread_id: i64, held_id: i64) -> ServiceResult<String> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if state.lanes.held_is_taken(held_id) {
        return Err(ServiceError::Conflict("already sent".into()));
    }
    let row = q::take(&state.pool, thread_id, held_id).await?.ok_or_else(|| ServiceError::Conflict("already sent".into()))?;
    publish(state, thread_id).await;
    Ok(row.text)
}

pub async fn without_sent(state: &AppState, thread_id: i64, rows: Vec<q::HeldRow>) -> ServiceResult<Vec<q::HeldRow>> {
    let mut keep = Vec::new();
    let mut sent = Vec::new();
    for row in rows {
        let done = match &row.client_id {
            Some(cid) => crate::db::client_ids::event_of(&state.pool, thread_id, cid).await?.is_some(),
            None => false,
        };
        if done { sent.push(row) } else { keep.push(row) }
    }
    if !sent.is_empty() {
        clear_held(state, thread_id, &sent).await;
    }
    Ok(keep)
}

pub async fn send_now(state: &AppState, thread_id: i64) -> ServiceResult<EventView> {
    state.disk.ensure_room()?;
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let taken = state.lanes.take_held(q::list(&state.pool, thread_id).await?);
    if taken.is_empty() {
        return Err(ServiceError::Conflict("nothing is queued".into()));
    }
    let mut rows = match without_sent(state, thread_id, taken.clone()).await {
        Ok(rows) => rows,
        Err(e) => {
            state.lanes.untake_held(&taken);
            return Err(e);
        }
    };
    if rows.is_empty() {
        publish(state, thread_id).await;
        return Err(ServiceError::Conflict("nothing is queued".into()));
    }
    loop {
        let text = rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join("\n\n");
        let ids: Vec<String> = rows.iter().filter_map(|r| r.client_id.clone()).collect();
        let (event, duplicate) = match state.send_message_ids(thread_id, &text, &ids).await {
            Ok(sent) => sent,
            Err(e) => {
                state.lanes.untake_held(&rows);
                publish(state, thread_id).await;
                return Err(e);
            }
        };
        if !duplicate {
            clear_held(state, thread_id, &rows).await;
            publish(state, thread_id).await;
            return Ok(event);
        }
        let rest = match without_sent(state, thread_id, rows.clone()).await {
            Ok(rest) => rest,
            Err(e) => {
                state.lanes.untake_held(&rows);
                return Err(e);
            }
        };
        if rest.is_empty() || rest.len() == rows.len() {
            state.lanes.untake_held(&rest);
            publish(state, thread_id).await;
            return Ok(event);
        }
        rows = rest;
    }
}

pub async fn sweep(state: &AppState, now: i64) -> usize {
    let cutoff = now - state.config.held_flush_secs * 1000;
    let threads = q::threads_older_than(&state.pool, cutoff).await.unwrap_or_default();
    let mut flushed = 0;
    for thread_id in threads {
        let working = state.workers.get(thread_id).is_some_and(|r| r.read(|s| s.working || s.catching_up()));
        if working {
            continue;
        }
        bugs::report_with(state, BugKind::HeldFlushedLate, None, &format!("held messages of thread {thread_id} waited over {} s without a turn end", state.config.held_flush_secs), BugContext::default().with("thread_id", thread_id)).await;
        state.note_turn_closed(thread_id, crate::db::now_ms());
        state.flush_held(thread_id).await;
        flushed += 1;
    }
    flushed
}
