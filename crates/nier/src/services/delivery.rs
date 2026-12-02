use crate::AppState;
use crate::db::events as events_q;
use crate::db::items::ItemRow;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use crate::services::conversation::{EventView, Append};
use crate::services::stream::StreamMsg;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use tokio::sync::mpsc;

pub enum Job {
    Message { event_id: i64, text: String, outbox: Option<Vec<ItemRow>> },
}

#[derive(Default)]
pub struct Lanes {
    senders: Mutex<HashMap<i64, mpsc::UnboundedSender<Job>>>,
    claimed: Mutex<HashSet<i64>>,
}

impl Lanes {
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
}

pub fn enqueue(state: &AppState, thread_id: i64, job: Job) {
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
            Job::Message { event_id, text, outbox } => deliver_message(&state, thread_id, event_id, &text, outbox).await,
        }
    }
}

async fn deliver_message(state: &AppState, thread_id: i64, event_id: i64, text: &str, outbox: Option<Vec<ItemRow>>) {
    let result = crate::services::workers::deliver_text(state, thread_id, text).await;
    match result {
        Ok(()) => {
            publish(state, thread_id, event_id, "delivered", None).await;
            if let Some(rows) = &outbox {
                if let Err(e) = crate::services::items::finalize_sent(state, rows).await {
                    tracing::error!(error = %e, "outbox rows were not closed after delivery");
                }
            }
        }
        Err(e) => {
            if !matches!(e, ServiceError::Conflict(_)) {
                bugs::report(state, BugKind::DeliveryFailed, None, &format!("a message of thread {thread_id} was not delivered: {e}")).await;
            }
            publish(state, thread_id, event_id, "failed", Some(&e.to_string())).await;
        }
    }
    if let Some(rows) = &outbox {
        state.lanes.release(rows);
    }
}

pub async fn publish(state: &AppState, thread_id: i64, event_id: i64, delivery: &str, error: Option<&str>) {
    if let Err(e) = events_q::set_delivery(&state.pool, event_id, delivery, error).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("delivery state write failed: {e}")).await;
    }
    state.bus.send(StreamMsg::Delivery { thread_id, event_id, state: delivery.to_string(), error: error.map(str::to_string) });
}

pub async fn append_message(state: &AppState, thread_id: i64, text: &str, sent_text: Option<&str>) -> ServiceResult<EventView> {
    let mut body = json!({"text": text, "delivery": "queued"});
    if let Some(full) = sent_text {
        body["sent_text"] = Value::String(full.to_string());
    }
    let event = crate::services::conversation::append(state, Append { thread_id, kind: "user_text", role: "user", body, internal: false, source_uuid: None, ts: None }).await;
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

pub async fn retry(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<()> {
    let row = failed_message(state, thread_id, event_id).await?;
    let body: Value = serde_json::from_str(&row.body_json).unwrap_or(Value::Null);
    let text = body.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    let sent_text = body.get("sent_text").and_then(Value::as_str).map(str::to_string);
    let outbox = match &sent_text {
        Some(_) => {
            let thread = crate::db::topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
            crate::services::items::take_outbox_block(state, thread.topic_id).await?.map(|(_, rows)| rows)
        }
        None => None,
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
