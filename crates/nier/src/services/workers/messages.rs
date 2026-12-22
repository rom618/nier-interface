use crate::AppState;
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::{self, Append, EventView};
use std::time::Duration;
use super::*;
use crate::services::ports::Accepted;
use crate::services::message::validate_message;

pub(super) fn mark_working(running: &Running) -> bool {
    running.apply(WorkerEvent::MessageSent, now_ms()).was_working
}

pub async fn send_raw(state: &AppState, thread_id: i64, text: &str, event: Append) -> ServiceResult<EventView> {
    let running = ensure(state, thread_id).await?;
    let event = conversation::append(state, event).await?.ok_or_else(|| ServiceError::Internal("event was not stored".into()))?;
    wait_bootstrap_turn(state, &running).await;
    mark_working(&running);
    broadcast_state(state, thread_id, "working");
    state.engine.send(&running.handle, text).await.map_err(|e| ServiceError::Internal(format!("message not sent: {e}")))?;
    tracing::info!(target: "applog", component = "conversation", thread = thread_id, worker = running.worker_id, event = event.id, chars = text.chars().count(), "message sent");
    Ok(event)
}

pub(super) async fn wait_bootstrap_turn(state: &AppState, running: &Running) {
    let deadline = std::time::Instant::now() + Duration::from_millis(state.config.bootstrap_wait_ms);
    while running.read(|s| s.awaiting_bootstrap && s.hold_through.is_none()) {
        if std::time::Instant::now() >= deadline {
            running.apply(WorkerEvent::AwaitBootstrap(false), now_ms());
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub async fn hold_after_interrupt(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<bool> {
    let running = ensure(state, thread_id).await?;
    wait_bootstrap_turn(state, &running).await;
    Ok(running.read(|s| s.hold_through.is_some_and(|id| id >= event_id)))
}

pub fn clear_hold(state: &AppState, thread_id: i64) {
    if let Some(running) = state.workers.get(thread_id) {
        running.apply(WorkerEvent::HoldCleared, now_ms());
    }
}

pub async fn deliver_text(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<()> {
    state.disk.ensure_room()?;
    let running = ensure(state, thread_id).await?;
    wait_bootstrap_turn(state, &running).await;
    let was_working = mark_working(&running);
    broadcast_state(state, thread_id, "working");
    if let Err(e) = state.engine.send(&running.handle, text).await {
        if !was_working {
            running.apply(WorkerEvent::SendFailed { was_working }, now_ms());
            broadcast_state(state, thread_id, "warm");
        }
        return Err(ServiceError::Internal(format!("message not sent: {e}")));
    }
    tracing::info!(target: "applog", component = "conversation", thread = thread_id, worker = running.worker_id, chars = text.chars().count(), "message sent");
    Ok(())
}

pub async fn accept_message(state: &AppState, thread_id: i64, text: &str, origin: Origin, context: Option<&str>, from_held: bool) -> ServiceResult<Accepted> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    match thread.state.as_str() {
        "done" => return Err(ServiceError::Conflict("thread is done".into())),
        "paused" => return Err(ServiceError::Conflict("thread is paused".into())),
        _ => {}
    }
    let outbox = match origin {
        Origin::Person => crate::services::items::take_outbox_block(state, thread.topic_id).await?,
        Origin::App => None,
    };
    let release = |rows: &Option<(String, Vec<crate::db::items::ItemRow>)>| {
        if let Some((_, rows)) = rows {
            state.lanes.release(rows);
        }
    };
    let own = match origin {
        Origin::Person => text.to_string(),
        Origin::App => crate::engine::from_app(text),
    };
    let (answers, ran) = match &outbox {
        Some((_, rows)) => crate::services::items::results_parts(rows),
        None => (None, None),
    };
    let notes: Vec<&str> = [context, ran.as_deref()].into_iter().flatten().collect();
    let sent = message_parts(&own, answers.as_deref(), &notes);
    let sent_text = (sent != text).then_some(sent);
    if let Some((block, rows)) = &outbox
        && let Err(e) = conversation::append(state, crate::services::items::results_event(thread_id, block, rows, None)).await
    {
        release(&outbox);
        return Err(e);
    }
    let appended = if from_held {
        crate::services::delivery::append_flush(state, thread_id, text, sent_text.as_deref(), outbox.is_some()).await
    } else {
        crate::services::delivery::append_message(state, thread_id, text, sent_text.as_deref(), outbox.is_some()).await
    };
    let event = match appended {
        Ok(e) => e,
        Err(e) => {
            release(&outbox);
            return Err(e);
        }
    };
    Ok(Accepted { event, sent_text: sent_text.unwrap_or_else(|| text.to_string()), outbox: outbox.map(|(_, rows)| rows) })
}

pub async fn send_message(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<EventView> {
    send_as(state, thread_id, text, Origin::Person, None).await
}

pub async fn send_with_context(state: &AppState, thread_id: i64, text: &str, context: &str) -> ServiceResult<EventView> {
    send_as(state, thread_id, text, Origin::Person, Some(context)).await
}

pub async fn send_from_app(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<EventView> {
    send_as(state, thread_id, text, Origin::App, None).await
}

pub(super) async fn send_as(state: &AppState, thread_id: i64, text: &str, origin: Origin, context: Option<&str>) -> ServiceResult<EventView> {
    state.disk.ensure_room()?;
    validate_message(text)?;
    let accepted = accept_message(state, thread_id, text, origin, context, false).await?;
    crate::services::delivery::enqueue(state, thread_id, crate::services::delivery::Job::Message { event_id: accepted.event.id, text: accepted.sent_text, outbox: accepted.outbox });
    Ok(accepted.event)
}

pub enum Posted {
    Sent(EventView, Vec<i64>),
    Held(i64),
}

pub async fn post_message(state: &AppState, thread_id: i64, text: &str, now: bool, client_id: Option<&str>) -> ServiceResult<Posted> {
    if let Some(cid) = client_id
        && let Some(row) = crate::db::client_ids::event_of(&state.pool, thread_id, cid).await?
    {
        return Ok(Posted::Sent(EventView::from(row), Vec::new()));
    }
    let posted = post_new(state, thread_id, text, now).await?;
    if let (Some(cid), Posted::Sent(e, _)) = (client_id, &posted) {
        crate::db::client_ids::set(&state.pool, e.id, cid).await?;
    }
    Ok(posted)
}

async fn post_new(state: &AppState, thread_id: i64, text: &str, now: bool) -> ServiceResult<Posted> {
    state.disk.ensure_room()?;
    validate_message(text)?;
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let overtaken = if matches!(thread.state.as_str(), "done" | "paused") { Vec::new() } else { crate::services::pending_overtake::overtake_thread(state, thread_id).await? };
    if overtaken.is_empty() && !now && !text.starts_with('!') && crate::services::held::should_hold(state, &thread).await? {
        return Ok(Posted::Held(crate::services::held::hold(state, thread_id, text).await?));
    }
    if !now && super::control::dialog_shown(state, thread_id).await {
        let note = overtaken.iter().filter(|o| o.blocked).filter_map(|o| o.context.as_deref()).collect::<Vec<_>>().join("\n");
        let held = if note.is_empty() { text.to_string() } else { format!("{note}\n{text}") };
        let id = crate::services::held::hold(state, thread_id, &held).await?;
        if let Err(e) = crate::services::pending_kept::adopt_thread(state, thread_id).await {
            tracing::warn!(error = %e, thread_id, "the open question dialog was not adopted as a form");
        }
        return Ok(Posted::Held(id));
    }
    let ids = overtaken.iter().filter(|o| !o.blocked).map(|o| o.pending_id).collect();
    let context = overtaken.iter().filter(|o| !o.blocked).filter_map(|o| o.context.as_deref()).collect::<Vec<_>>().join("\n");
    let event = if context.is_empty() { send_message(state, thread_id, text).await? } else { send_with_context(state, thread_id, text, &context).await? };
    Ok(Posted::Sent(event, ids))
}
