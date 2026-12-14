use crate::AppState;
use crate::db::events as events_q;
use crate::db::held::HeldRow;
use crate::db::items::ItemRow;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use crate::services::conversation::{EventView, Append};
use crate::services::stream::StreamMsg;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

pub enum Job {
    Message { event_id: i64, text: String, outbox: Option<Vec<ItemRow>> },
    Flush,
    Restart,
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
        self.pending.lock().unwrap().get(&thread_id).is_some_and(|n| *n > 0)
    }

    pub fn delivering(&self) -> usize {
        self.pending.lock().unwrap().values().sum::<usize>() + self.flushing.load(Ordering::SeqCst)
    }

    fn started(&self, thread_id: i64) {
        *self.pending.lock().unwrap().entry(thread_id).or_insert(0) += 1;
    }

    fn finished(&self, thread_id: i64) {
        let mut map = self.pending.lock().unwrap();
        if let Some(n) = map.get_mut(&thread_id) {
            *n = n.saturating_sub(1);
        }
    }

    pub fn claim_free(&self, rows: Vec<ItemRow>) -> Vec<ItemRow> {
        let mut set = self.claimed.lock().unwrap();
        let free: Vec<ItemRow> = rows.into_iter().filter(|r| !set.contains(&r.id)).collect();
        set.extend(free.iter().map(|r| r.id));
        free
    }

    pub fn release(&self, rows: &[ItemRow]) {
        let mut set = self.claimed.lock().unwrap();
        for r in rows {
            set.remove(&r.id);
        }
    }

    pub fn take_held(&self, rows: Vec<HeldRow>) -> Vec<HeldRow> {
        let mut set = self.held_taken.lock().unwrap();
        let free: Vec<HeldRow> = rows.into_iter().filter(|r| !set.contains(&r.id)).collect();
        set.extend(free.iter().map(|r| r.id));
        free
    }

    pub fn untake_held(&self, rows: &[HeldRow]) {
        let mut set = self.held_taken.lock().unwrap();
        for r in rows {
            set.remove(&r.id);
        }
    }

    pub fn held_is_taken(&self, id: i64) -> bool {
        self.held_taken.lock().unwrap().contains(&id)
    }
}

pub async fn clear_held(state: &AppState, thread_id: i64, rows: &[HeldRow]) {
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    if let Err(e) = crate::db::held::delete_ids(&state.pool, thread_id, &ids).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("sent held messages not cleared: {e}")).await;
    }
    state.lanes.untake_held(rows);
}

pub fn enqueue(state: &AppState, thread_id: i64, job: Job) {
    if matches!(job, Job::Message { .. }) {
        state.lanes.started(thread_id);
    }
    let mut senders = state.lanes.senders.lock().unwrap();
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
                let delivered = deliver_message(&state, thread_id, event_id, &text, outbox).await;
                state.lanes.finished(thread_id);
                if !delivered {
                    flush(&state, thread_id).await;
                }
            }
            Job::Flush => flush(&state, thread_id).await,
            Job::Restart => {
                if let Err(e) = crate::services::workers::restart_resume(&state, thread_id).await {
                    tracing::warn!(error = %e, thread_id, "restart after the turn failed");
                }
            }
        }
    }
}

async fn deliver_message(state: &AppState, thread_id: i64, event_id: i64, text: &str, outbox: Option<Vec<ItemRow>>) -> bool {
    let result = crate::services::workers::deliver_text(state, thread_id, text).await;
    let ok = result.is_ok();
    match result {
        Ok(()) => {
            publish(state, thread_id, event_id, "delivered", None).await;
            crate::services::workers::background_for_message(state, thread_id);
            if let Some(rows) = &outbox {
                if let Err(e) = crate::services::items::finalize_sent(state, rows).await {
                    tracing::error!(error = %e, "outbox rows were not closed after delivery");
                }
            }
        }
        Err(e) => {
            if !matches!(e, ServiceError::Conflict(_) | ServiceError::DiskFull(_)) {
                bugs::report(state, BugKind::DeliveryFailed, None, &format!("a message of thread {thread_id} was not delivered: {e}")).await;
            }
            publish(state, thread_id, event_id, "failed", Some(&e.to_string())).await;
        }
    }
    if let Some(rows) = &outbox {
        state.lanes.release(rows);
    }
    ok
}

pub async fn flush(state: &AppState, thread_id: i64) {
    if state.workers.get(thread_id).is_some_and(|r| crate::services::workers::turn_active(&r)) {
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
    crate::services::held::publish(state, thread_id).await;
    let text = rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join("\n\n");
    state.lanes.flushing.fetch_add(1, Ordering::SeqCst);
    match crate::services::workers::accept_message(state, thread_id, &text, crate::services::workers::Origin::Person, None, true).await {
        Ok(accepted) => {
            deliver_message(state, thread_id, accepted.event.id, &accepted.sent_text, accepted.outbox).await;
            clear_held(state, thread_id, &rows).await;
        }
        Err(e) => {
            tracing::warn!(error = %e, thread_id, "held messages could not be delivered");
            state.lanes.untake_held(&rows);
        }
    }
    state.lanes.flushing.fetch_sub(1, Ordering::SeqCst);
    crate::services::held::publish(state, thread_id).await;
}

pub async fn publish(state: &AppState, thread_id: i64, event_id: i64, delivery: &str, error: Option<&str>) {
    if let Err(e) = events_q::set_delivery(&state.pool, event_id, delivery, error).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("delivery state write failed: {e}")).await;
    }
    state.bus.send(StreamMsg::Delivery { thread_id, event_id, state: delivery.to_string(), error: error.map(str::to_string) });
}

pub async fn append_message(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>, carries_outbox: bool) -> ServiceResult<EventView> {
    append_with(state, thread_id, text, sent_text, carries_outbox, false).await
}

pub async fn append_flush(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>, carries_outbox: bool) -> ServiceResult<EventView> {
    append_with(state, thread_id, text, sent_text, carries_outbox, true).await
}

async fn append_with(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>, carries_outbox: bool, from_held: bool) -> ServiceResult<EventView> {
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
    store_message(state, Append { thread_id, kind: "user_text", role: "user", body, internal: false, source_uuid: None, ts: None }).await
}

async fn store_message(state: &AppState, a: Append) -> ServiceResult<EventView> {
    let event = crate::services::conversation::append(state, a).await;
    match event {
        Ok(Some(e)) => Ok(e),
        Ok(None) => Err(ServiceError::Internal("message event was not stored".into())),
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

pub const WHY_RESTARTED: &str = "Nier restarted before delivery";
pub const WHY_HELD_RESENT: &str = "Nier restarted; the held messages will be sent again";

pub async fn confirm_restarted(state: &AppState, thread_id: i64, ids: &[i64]) {
    match events_q::failed_with(&state.pool, ids, WHY_RESTARTED).await {
        Ok(found) => {
            for id in found {
                publish(state, thread_id, id, "delivered", None).await;
            }
        }
        Err(e) => bugs::report(state, BugKind::DbWriteFailed, None, &format!("delivery state read failed: {e}")).await,
    }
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
