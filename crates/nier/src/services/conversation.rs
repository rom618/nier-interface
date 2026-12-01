use crate::AppState;
use crate::db::events::{self as q, EventRow, NewEvent, SearchHit};
use crate::db::{now_ms, topics};
use crate::error::{ServiceError, ServiceResult};
use crate::services::redact;
use crate::services::stream::StreamMsg;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct EventView {
    pub id: i64,
    pub thread_id: i64,
    pub seq: i64,
    pub ts: i64,
    pub kind: String,
    pub role: String,
    pub body: Value,
}

impl From<EventRow> for EventView {
    fn from(r: EventRow) -> Self {
        let body = serde_json::from_str(&r.body_json).unwrap_or(Value::Null);
        EventView { id: r.id, thread_id: r.thread_id, seq: r.seq, ts: r.ts, kind: r.kind, role: r.role, body }
    }
}

pub struct Append {
    pub thread_id: i64,
    pub kind: &'static str,
    pub role: &'static str,
    pub body: Value,
    pub internal: bool,
    pub source_uuid: Option<String>,
    pub ts: Option<i64>,
}

pub const MAX_MESSAGE_BYTES: usize = 100_000;

pub fn searchable_text(kind: &str, body: &Value) -> Option<String> {
    if matches!(kind, "user_text" | "assistant_text" | "button") {
        body.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string)
    } else {
        None
    }
}

pub fn match_expression(q: &str) -> Option<String> {
    let terms: Vec<String> = q.split_whitespace().map(|w| format!("\"{}\"", w.replace('"', "\"\""))).collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

pub async fn append(state: &AppState, a: Append) -> ServiceResult<Option<EventView>> {
    let thread = topics::get_thread(&state.pool, a.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let (body, _) = redact::redact_body(a.kind, &a.body, &redact::live_paths(state));
    let body_json = body.to_string();
    let fts = if a.internal { None } else { searchable_text(a.kind, &body) };
    let ts = a.ts.unwrap_or_else(now_ms);
    let row = q::append(
        &state.pool,
        &NewEvent {
            thread_id: a.thread_id,
            topic_id: thread.topic_id,
            ts,
            kind: a.kind,
            role: a.role,
            body_json: &body_json,
            internal: a.internal,
            source_uuid: a.source_uuid.as_deref(),
            fts_text: fts.as_deref(),
        },
    )
    .await?;
    let Some(row) = row else { return Ok(None) };
    topics::touch_topic(&state.pool, thread.topic_id, ts).await?;
    let view = EventView::from(row);
    if !a.internal {
        state.bus.send(StreamMsg::Event { thread_id: a.thread_id, event: view.clone() });
    }
    Ok(Some(view))
}

pub async fn claim_echo(state: &AppState, thread_id: i64, text: &str, uuid: &str) -> ServiceResult<Option<i64>> {
    let (text, _) = redact::redact("user_text", text.trim(), &redact::live_paths(state));
    Ok(q::claim_unconfirmed_user_text(&state.pool, thread_id, text.trim(), uuid).await?)
}

pub async fn page(state: &AppState, thread_id: i64, before_seq: Option<i64>, limit: Option<i64>) -> ServiceResult<Vec<EventView>> {
    topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let limit = limit.unwrap_or(50).clamp(1, 200);
    Ok(q::visible_page(&state.pool, thread_id, before_seq, limit).await?.into_iter().map(EventView::from).collect())
}

pub async fn search(state: &AppState, query: &str, limit: Option<i64>, topic_id: Option<i64>) -> ServiceResult<Vec<SearchHit>> {
    let Some(expr) = match_expression(query) else { return Ok(Vec::new()) };
    let limit = limit.unwrap_or(20).clamp(1, 100);
    Ok(q::search(&state.pool, &expr, topic_id, limit).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_expression_quotes_terms() {
        assert_eq!(match_expression("foo bar").unwrap(), "\"foo\" \"bar\"");
        assert_eq!(match_expression("a\"b").unwrap(), "\"a\"\"b\"");
        assert!(match_expression("   ").is_none());
    }

    #[test]
    fn only_text_kinds_are_searchable() {
        assert_eq!(searchable_text("user_text", &serde_json::json!({"text": "hi"})).unwrap(), "hi");
        assert!(searchable_text("tool_call", &serde_json::json!({"text": "hi"})).is_none());
        assert!(searchable_text("user_text", &serde_json::json!({"text": ""})).is_none());
    }
}
