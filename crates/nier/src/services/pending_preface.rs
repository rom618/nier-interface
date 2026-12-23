use crate::AppState;
use crate::db::items as items_q;
use crate::db::pending as q;
use crate::error::ServiceResult;
use crate::services::ports::WorkerControl;
use serde_json::Value;

const PREFACE_WAIT_MS: u64 = 8000;

pub fn same_payload(row_json: &str, stored: &Value) -> bool {
    serde_json::from_str::<Value>(row_json).is_ok_and(|mut row| {
        if let Some(object) = row.as_object_mut() {
            object.remove("preface");
        }
        row == *stored
    })
}

pub fn unread(row_json: &str) -> bool {
    serde_json::from_str::<Value>(row_json).is_ok_and(|row| row.get("preface").is_none())
}

pub fn spawn(state: &AppState, thread_id: i64, pending_id: i64) {
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = attach_preface(&state, thread_id, pending_id).await {
            tracing::warn!(target: "applog", component = "pending", pending = pending_id, thread = thread_id, error = %e, "the text above a question was not read from the pane");
        }
    });
}

async fn attach_preface(state: &AppState, thread_id: i64, pending_id: i64) -> ServiceResult<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(PREFACE_WAIT_MS);
    let text = loop {
        if let Some(text) = state.dialog_text(thread_id).await? {
            break text;
        }
        if std::time::Instant::now() >= deadline {
            tracing::info!(target: "applog", component = "pending", thread_id, pending = pending_id, reason = "dialog not seen on the pane within the wait", "no preface for the question");
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    if text.is_empty() {
        tracing::info!(target: "applog", component = "pending", thread_id, pending = pending_id, reason = "no text above the dialog", "no preface for the question");
        return Ok(());
    }
    if !q::set_preface(&state.pool, pending_id, &text).await? {
        tracing::info!(target: "applog", component = "pending", thread_id, pending = pending_id, reason = "the question was answered before its text was read", "no preface for the question");
        return Ok(());
    }
    if let Some(item) = items_q::by_pending(&state.pool, pending_id).await? {
        crate::services::items::publish(state, item).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_form_with_its_preface_is_still_the_form_the_hook_asks_again() {
        let form = json!({"verb": "question", "text": "Which?", "questions": [{"question": "Which?"}]});
        let mut stored = form.clone();
        stored["preface"] = json!("Two proposals.");
        assert!(same_payload(&stored.to_string(), &form));
        assert!(same_payload(&form.to_string(), &form));
        let mut other = form.clone();
        other["text"] = json!("Else?");
        assert!(!same_payload(&stored.to_string(), &other));
    }
}
