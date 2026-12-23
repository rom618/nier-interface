use crate::util::sync::lock;
use crate::AppState;
use crate::db::events as events_q;
use crate::db::held::HeldRow;
use crate::db::items::ItemRow;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugContext, BugKind};
use crate::services::conversation::{Append, Appended, EventView};
pub use crate::services::conversation::{WHY_DIALOG_OPEN, WHY_HELD_RESENT, WHY_INTERRUPTED_START, WHY_RESTARTED, confirm_echoed, publish};
use crate::services::ports::WorkerControl;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

pub enum Job {
    Message { event_id: i64, text: String, outbox: Option<Vec<ItemRow>> },
    Flush,
    Restart,
    Repair { event_id: i64 },
    Settle { worker_id: i64, seen: i64 },
}

#[derive(Default)]
pub struct Lanes {
    senders: Mutex<HashMap<i64, mpsc::UnboundedSender<Job>>>,
    claimed: Mutex<HashSet<i64>>,
    pending: Mutex<HashMap<i64, usize>>,
    held_taken: Mutex<HashSet<i64>>,
    flushing: AtomicUsize,
}

impl Lanes {
    pub fn busy(&self, thread_id: i64) -> bool {
        lock(&self.pending).get(&thread_id).is_some_and(|n| *n > 0)
    }

    pub fn delivering(&self) -> usize {
        lock(&self.pending).values().sum::<usize>() + self.flushing.load(Ordering::SeqCst)
    }

    fn started(&self, thread_id: i64) {
        *lock(&self.pending).entry(thread_id).or_insert(0) += 1;
    }

    fn finished(&self, thread_id: i64) {
        let mut map = lock(&self.pending);
        if let Some(n) = map.get_mut(&thread_id) {
            *n = n.saturating_sub(1);
        }
    }

    pub fn claim_free(&self, rows: Vec<ItemRow>) -> Vec<ItemRow> {
        let mut set = lock(&self.claimed);
        let free: Vec<ItemRow> = rows.into_iter().filter(|r| !set.contains(&r.id)).collect();
        set.extend(free.iter().map(|r| r.id));
        free
    }

    pub fn release(&self, rows: &[ItemRow]) {
        let mut set = lock(&self.claimed);
        for r in rows {
            set.remove(&r.id);
        }
    }

    pub fn take_held(&self, rows: Vec<HeldRow>) -> Vec<HeldRow> {
        let mut set = lock(&self.held_taken);
        let free: Vec<HeldRow> = rows.into_iter().filter(|r| !set.contains(&r.id)).collect();
        set.extend(free.iter().map(|r| r.id));
        free
    }

    pub fn untake_held(&self, rows: &[HeldRow]) {
        let mut set = lock(&self.held_taken);
        for r in rows {
            set.remove(&r.id);
        }
    }

    pub fn held_is_taken(&self, id: i64) -> bool {
        lock(&self.held_taken).contains(&id)
    }
}

pub fn enqueue(state: &AppState, thread_id: i64, job: Job) {
    if matches!(job, Job::Message { .. }) {
        state.lanes.started(thread_id);
    }
    let mut senders = lock(&state.lanes.senders);
    let tx = senders.entry(thread_id).or_insert_with(|| {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(run_lane(state.clone(), thread_id, rx));
        tx
    });
    let _ = tx.send(job);
}

async fn run_lane(state: AppState, thread_id: i64, mut rx: mpsc::UnboundedReceiver<Job>) {
    while let Some(job) = rx.recv().await {
        match job {
            Job::Message { event_id, text, outbox } => {
                let outcome = deliver_message(&state, thread_id, event_id, &text, outbox).await;
                state.lanes.finished(thread_id);
                if outcome == Outcome::Failed {
                    flush(&state, thread_id).await;
                }
            }
            Job::Flush => flush(&state, thread_id).await,
            Job::Repair { event_id } => resend(&state, thread_id, event_id).await,
            Job::Settle { worker_id, seen } => state.settle_interrupt(thread_id, worker_id, seen).await,
            Job::Restart => {
                if let Err(e) = state.restart_resume(thread_id).await {
                    tracing::warn!(error = %e, thread_id, "restart after the turn failed");
                }
            }
        }
    }
}

async fn resend(state: &AppState, thread_id: i64, event_id: i64) {
    let Ok(Some(row)) = events_q::live_user_text(&state.pool, thread_id, event_id).await else { return };
    let body: Value = serde_json::from_str(&row.body_json).unwrap_or(Value::Null);
    if body.get("delivery").and_then(Value::as_str) != Some("delivered") || row.source_uuid.is_some() {
        return;
    }
    let text = body.get("sent_text").or_else(|| body.get("text")).and_then(Value::as_str).unwrap_or("").to_string();
    if let Err(e) = state.deliver_text(thread_id, &text).await {
        tracing::warn!(error = %e, thread_id, event_id, "resend of a message with no echo failed");
    }
}

#[derive(PartialEq)]
enum Outcome {
    Delivered,
    Failed,
    Held,
}

async fn deliver_message(state: &AppState, thread_id: i64, event_id: i64, text: &str, outbox: Option<Vec<ItemRow>>) -> Outcome {
    let result = match state.hold_after_interrupt(thread_id, event_id).await {
        Ok(true) => {
            publish(state, thread_id, event_id, "failed", Some(WHY_INTERRUPTED_START)).await;
            if let Some(rows) = &outbox {
                state.lanes.release(rows);
            }
            return Outcome::Held;
        }
        Ok(false) if state.dialog_shown(thread_id).await => Err(ServiceError::Conflict(WHY_DIALOG_OPEN.into())),
        Ok(false) => state.deliver_text(thread_id, text).await,
        Err(e) => Err(e),
    };
    let ok = result.is_ok();
    match result {
        Ok(()) => {
            if crate::db::pending::count_open_for_thread(&state.pool, thread_id).await.unwrap_or(0) > 0
                && let Err(e) = events_q::set_during_form(&state.pool, event_id).await
            {
                tracing::warn!(error = %e, event_id, "during_form flag not written");
            }
            publish(state, thread_id, event_id, "delivered", None).await;
            state.background_for_message(thread_id);
            if let Some(rows) = &outbox {
                if let Err(e) = crate::services::items::finalize_sent(state, rows).await {
                    tracing::error!(error = %e, "outbox rows were not closed after delivery");
                }
            }
        }
        Err(e) => {
            if !matches!(e, ServiceError::Conflict(_) | ServiceError::DiskFull(_)) {
                bugs::report_with(state, BugKind::DeliveryFailed, None, &format!("a message of thread {thread_id} was not delivered: {e}"), BugContext::default().with("thread_id", thread_id)).await;
            }
            publish(state, thread_id, event_id, "failed", Some(&e.to_string())).await;
        }
    }
    if let Some(rows) = &outbox {
        state.lanes.release(rows);
    }
    if ok { Outcome::Delivered } else { Outcome::Failed }
}

pub async fn flush(state: &AppState, thread_id: i64) {
    loop {
        if state.turn_active(thread_id) || state.dialog_shown(thread_id).await {
            return;
        }
        let rows = match crate::db::held::list(&state.pool, thread_id).await {
            Ok(rows) => state.lanes.take_held(rows),
            Err(e) => {
                bugs::report(state, BugKind::DbWriteFailed, None, &format!("held messages not read: {e}")).await;
                return;
            }
        };
        if rows.is_empty() {
            return;
        }
        let rows = match crate::services::held::without_sent(state, thread_id, rows.clone()).await {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(error = %e, thread_id, "held messages not checked against what was sent");
                state.lanes.untake_held(&rows);
                return;
            }
        };
        crate::services::held::publish(state, thread_id).await;
        if rows.is_empty() || !flush_taken(state, thread_id, rows).await {
            return;
        }
    }
}

pub async fn flush_taken(state: &AppState, thread_id: i64, rows: Vec<HeldRow>) -> bool {
    let text = rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join("\n\n");
    state.lanes.flushing.fetch_add(1, Ordering::SeqCst);
    let ids: Vec<String> = rows.iter().filter_map(|r| r.client_id.clone()).collect();
    let mut again = false;
    match state.accept_message(thread_id, &text, crate::services::message::Origin::Person, None, true, &ids).await {
        Ok(accepted) if accepted.duplicate => {
            match crate::services::held::without_sent(state, thread_id, rows.clone()).await {
                Ok(rest) if rest.len() < rows.len() => {
                    state.lanes.untake_held(&rest);
                    again = !rest.is_empty();
                }
                Ok(_) => state.lanes.untake_held(&rows),
                Err(e) => {
                    tracing::warn!(error = %e, thread_id, "held messages not checked against what was sent");
                    state.lanes.untake_held(&rows);
                }
            }
        }
        Ok(accepted) => {
            deliver_message(state, thread_id, accepted.event.id, &accepted.sent_text, accepted.outbox).await;
            crate::services::held::clear_held(state, thread_id, &rows).await;
        }
        Err(e) => {
            tracing::warn!(error = %e, thread_id, "held messages could not be delivered");
            state.lanes.untake_held(&rows);
        }
    }
    state.lanes.flushing.fetch_sub(1, Ordering::SeqCst);
    crate::services::held::publish(state, thread_id).await;
    again
}

pub async fn append_message(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>, carries_outbox: bool) -> ServiceResult<EventView> {
    match append_message_ids(state, thread_id, text, sent_text, carries_outbox, &[]).await? {
        Appended::Stored(e) | Appended::Duplicate(e) => Ok(e),
        Appended::Ignored => Err(ServiceError::Internal("message event was not stored".into())),
    }
}

pub async fn append_message_ids(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>, carries_outbox: bool, client_ids: &[String]) -> ServiceResult<Appended> {
    append_with(state, thread_id, text, sent_text, carries_outbox, false, client_ids).await
}

pub async fn append_flush(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>, carries_outbox: bool) -> ServiceResult<EventView> {
    match append_flush_ids(state, thread_id, text, sent_text, carries_outbox, &[]).await? {
        Appended::Stored(e) | Appended::Duplicate(e) => Ok(e),
        Appended::Ignored => Err(ServiceError::Internal("message event was not stored".into())),
    }
}

pub async fn append_flush_ids(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>, carries_outbox: bool, client_ids: &[String]) -> ServiceResult<Appended> {
    append_with(state, thread_id, text, sent_text, carries_outbox, true, client_ids).await
}

async fn append_with(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>, carries_outbox: bool, from_held: bool, client_ids: &[String]) -> ServiceResult<Appended> {
    let mut body = json!({"text": text, "delivery": "queued"});
    if from_held {
        body["from_held"] = Value::Bool(true);
    }
    if let Some(full) = sent_text {
        body["sent_text"] = Value::String(full.to_string());
    }
    if carries_outbox {
        body["outbox"] = Value::Bool(true);
    }
    store_message(state, Append { thread_id, kind: "user_text", role: "user", body, internal: false, source_uuid: None, ts: None }, client_ids).await
}

async fn store_message(state: &AppState, a: Append, client_ids: &[String]) -> ServiceResult<Appended> {
    match crate::services::conversation::append_ids(state, a, client_ids).await {
        Ok(Appended::Ignored) => Err(ServiceError::Internal("message event was not stored".into())),
        Ok(stored) => Ok(stored),
        Err(e) => {
            bugs::report(state, BugKind::DbWriteFailed, None, &format!("message write failed: {e}")).await;
            Err(e)
        }
    }
}

async fn failed_message(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<events_q::EventRow> {
    let row = events_q::live_user_text(&state.pool, thread_id, event_id).await?.ok_or(ServiceError::NotFound)?;
    let body: Value = serde_json::from_str(&row.body_json).unwrap_or(Value::Null);
    if body.get("delivery").and_then(Value::as_str) != Some("failed") {
        return Err(ServiceError::Conflict("only a message that failed can be retried".into()));
    }
    Ok(row)
}

pub async fn fail_left_queued(state: &AppState) -> ServiceResult<usize> {
    let failed = events_q::fail_stale_queued(&state.pool, WHY_RESTARTED, WHY_HELD_RESENT).await?;
    if !failed.is_empty() {
        tracing::warn!(count = failed.len(), "messages left queued by a restart marked failed");
    }
    Ok(failed.len())
}

pub async fn retry(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<()> {
    let row = failed_message(state, thread_id, event_id).await?;
    state.disk.ensure_room()?;
    let body: Value = serde_json::from_str(&row.body_json).unwrap_or(Value::Null);
    let text = body.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    let sent_text = body.get("sent_text").and_then(Value::as_str).map(str::to_string);
    let outbox = if body.get("outbox").and_then(Value::as_bool) == Some(true) {
        let thread = crate::db::topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
        crate::services::items::take_outbox_block(state, thread.topic_id).await?.map(|(_, rows)| rows)
    } else {
        None
    };
    if let Err(e) = events_q::clear_repair(&state.pool, event_id).await {
        tracing::warn!(error = %e, event_id, "repair marks not cleared before a retry");
    }
    state.clear_hold(thread_id);
    publish(state, thread_id, event_id, "queued", None).await;
    enqueue(state, thread_id, Job::Message { event_id, text: sent_text.unwrap_or(text), outbox });
    Ok(())
}

pub async fn withdraw(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<()> {
    let row = events_q::live_user_text(&state.pool, thread_id, event_id).await?.ok_or(ServiceError::NotFound)?;
    let body: Value = serde_json::from_str(&row.body_json).unwrap_or(Value::Null);
    if body.get("delivery").and_then(Value::as_str) != Some("failed") {
        return Err(ServiceError::Conflict("only a message that failed can be withdrawn".into()));
    }
    events_q::withdraw(&state.pool, thread_id, event_id).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Lanes;
    use std::sync::atomic::Ordering;

    #[test]
    fn delivering_counts_message_jobs_and_held_flushes() {
        let lanes = Lanes::default();
        assert_eq!(lanes.delivering(), 0);
        lanes.started(1);
        lanes.started(2);
        lanes.flushing.fetch_add(1, Ordering::SeqCst);
        assert_eq!(lanes.delivering(), 3);
        lanes.finished(1);
        lanes.finished(2);
        lanes.flushing.fetch_sub(1, Ordering::SeqCst);
        assert_eq!(lanes.delivering(), 0);
    }
}
