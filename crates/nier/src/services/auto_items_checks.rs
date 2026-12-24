use crate::AppState;
use crate::db::auto_item_checks::{self as checks_q, Check};
use crate::db::{events as events_q, items as items_q};
use crate::error::ServiceResult;
use crate::services::auto_items::run;
use crate::services::model::turn::TurnReply;
use std::time::Duration;

impl crate::services::ports::TurnHooks for AppState {
    fn after_turn(&self, thread_id: i64, reply: TurnReply) {
        after_turn(self, thread_id, reply)
    }
}

/// Called at the end of a worker turn: classifies the final reply in the background when the turn made no item for the person.
fn after_turn(state: &AppState, thread_id: i64, reply: TurnReply) {
    if !state.config.auto_items || reply.asked || reply.text.trim().is_empty() {
        return;
    }
    let Some(event_id) = reply.event_id else { return };
    let check = Check { thread_id, event_id, reply: reply.text, turn_started: reply.started };
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = checks_q::save(&state.pool, &check).await {
            tracing::warn!(thread_id, error = %e, "the check of the reply was not saved: a restart would lose it");
        }
        classify(&state, &check).await;
        done(&state, &check).await;
    });
}

/// The checks a restart cut off. Read before the workers are rebuilt: their catch-up saves new ones, already running.
pub async fn cut_off(state: &AppState) -> ServiceResult<Vec<Check>> {
    if !state.config.auto_items {
        return Ok(Vec::new());
    }
    Ok(checks_q::all(&state.pool).await?)
}

/// Checks these replies again, one after the other.
pub fn resume(state: &AppState, checks: Vec<Check>) {
    let state = state.clone();
    tokio::spawn(async move {
        for check in checks {
            let thread_id = check.thread_id;
            match moved_on(&state, &check).await {
                Ok(false) => {
                    tracing::info!(thread_id, "checking again the reply a restart cut off");
                    classify(&state, &check).await;
                }
                Ok(true) => tracing::info!(thread_id, "no new check of the reply a restart cut off: the thread moved on"),
                Err(e) => {
                    tracing::warn!(thread_id, error = %e, "the reply a restart cut off was not checked again");
                    continue;
                }
            }
            done(&state, &check).await;
        }
    });
}

async fn moved_on(state: &AppState, check: &Check) -> ServiceResult<bool> {
    Ok(items_q::assistant_text_after(&state.pool, check.thread_id, check.event_id).await? || events_q::last_text_kind(&state.pool, check.thread_id).await?.as_deref() == Some("user_text"))
}

async fn classify(state: &AppState, check: &Check) {
    let Check { thread_id, event_id, ref reply, turn_started } = *check;
    let Err(e) = run(state, thread_id, reply, event_id, turn_started).await else { return };
    tracing::warn!(thread_id, error = %e, "items from the reply not made");
    if !matches!(e, crate::error::ServiceError::Timeout(_)) {
        return;
    }
    let delay = Duration::from_millis(state.config.auto_items_retry_ms);
    tracing::info!(thread_id, retry_in_ms = delay.as_millis() as u64, "classifying the reply again after a timeout");
    tokio::time::sleep(delay).await;
    match items_q::assistant_text_after(&state.pool, thread_id, event_id).await {
        Ok(false) => {}
        Ok(true) => return tracing::info!(thread_id, "no retry: a newer reply exists"),
        Err(e) => return tracing::warn!(thread_id, error = %e, "no retry: the newer replies could not be read"),
    }
    match run(state, thread_id, reply, event_id, turn_started).await {
        Ok(made) => tracing::info!(thread_id, made = made.len(), "the retry classified the reply"),
        Err(e) => tracing::warn!(thread_id, error = %e, "items from the reply not made after the retry"),
    }
}

async fn done(state: &AppState, check: &Check) {
    if let Err(e) = checks_q::done(&state.pool, check.thread_id, check.event_id).await {
        tracing::warn!(thread_id = check.thread_id, error = %e, "the finished check of the reply was not removed");
    }
}
