use crate::AppState;
use crate::db::events::{self as q, EventRow, NewEvent};
pub use crate::db::events::SearchHit;
pub use crate::db::search_all::AllHit;
use crate::db::{now_ms, topics};
use crate::error::{ServiceError, ServiceResult};
use crate::db::events as events_q;
use crate::services::bugs::{self, BugKind};
use crate::services::redact;
use crate::services::stream::StreamMsg;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;

pub use crate::services::model::event::{Append, AppSender, EventView};

impl From<EventRow> for EventView {
    fn from(r: EventRow) -> Self {
        let body = serde_json::from_str(&r.body_json).unwrap_or(Value::Null);
        let from_app = (r.kind == "user_text" && crate::engine::is_app_message(&body)).then(|| {
            let text = body.get("text").and_then(Value::as_str).unwrap_or_default();
            let text = crate::engine::without_app_label(text);
            match crate::services::model::event::parse_header(text) {
                Some((topic_id, topic, thread_id, thread)) => AppSender::Agent { topic_id, topic, thread_id, thread },
                None if text.starts_with(crate::services::model::event::LAPOSTE_INTRO) => AppSender::Laposte { sender: None },
                None => AppSender::App,
            }
        });
        EventView { id: r.id, thread_id: r.thread_id, seq: r.seq, ts: r.ts, kind: r.kind, role: r.role, body, from_app }
    }
}

fn sender_of_header(header: &str) -> Option<String> {
    let rest = header.split_once("message de ")?.1;
    Some(rest.split(" (").next()?.trim().to_string()).filter(|s| !s.is_empty())
}

pub async fn views(state: &AppState, rows: Vec<EventRow>) -> ServiceResult<Vec<EventView>> {
    let mut views: Vec<EventView> = rows.into_iter().map(EventView::from).collect();
    let forwards: Vec<i64> = views.iter().filter(|v| matches!(v.from_app, Some(AppSender::Laposte { .. }))).map(|v| v.id).collect();
    if forwards.is_empty() {
        return Ok(views);
    }
    let senders = crate::db::laposte::senders_of_events(&state.pool, &forwards).await?;
    for v in &mut views {
        if let Some(AppSender::Laposte { sender }) = &mut v.from_app {
            *sender = senders.iter().find(|(id, ..)| *id == v.id).and_then(|(_, person, header)| person.clone().or_else(|| header.as_deref().and_then(sender_of_header)));
        }
    }
    Ok(views)
}

pub async fn republish(state: &AppState, thread_id: i64, event_id: i64) -> ServiceResult<()> {
    let Some(row) = q::live_user_text(&state.pool, thread_id, event_id).await? else { return Ok(()) };
    for event in views(state, vec![row]).await? {
        state.bus.send(StreamMsg::Event { thread_id, event });
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RewindOut {
    pub dry_run: bool,
    pub hidden: i64,
    pub text: String,
}

pub async fn mark_read(state: &AppState, thread_id: i64, seq: Option<i64>) -> ServiceResult<i64> {
    topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(q::mark_read(&state.pool, thread_id, seq).await?)
}

pub async fn rewind(state: &AppState, thread_id: i64, event_id: i64, dry_run: bool) -> ServiceResult<RewindOut> {
    topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let target = q::live_user_text(&state.pool, thread_id, event_id).await?.ok_or(ServiceError::NotFound)?;
    let hidden = q::count_messages_from(&state.pool, thread_id, target.seq).await?;
    let text = serde_json::from_str::<Value>(&target.body_json).ok().and_then(|b| b.get("text").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
    let out = RewindOut { dry_run, hidden, text };
    let running_busy = state.busy(thread_id).await;
    let busy = running_busy || state.lanes.busy(thread_id) || crate::db::pending::count_open_for_thread(&state.pool, thread_id).await? > 0;
    if busy {
        return Err(ServiceError::Conflict("the agent is working; rewind when it is idle".into()));
    }
    if dry_run {
        return Ok(out);
    }
    q::mark_rewound(&state.pool, thread_id, target.seq, now_ms()).await?;
    crate::services::tasks::on_rewind(state, thread_id).await;
    append(state, Append { thread_id, kind: "marker", role: "system", body: serde_json::json!({"kind": "rewind", "text": "Rewound to an earlier message"}), internal: false, source_uuid: None, ts: None }).await?;
    state.restart_after_rewind(thread_id).await?;
    Ok(out)
}

pub use crate::services::message::MAX_MESSAGE_BYTES;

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
    Ok(match append_ids(state, a, &[]).await? {
        Appended::Stored(e) => Some(e),
        _ => None,
    })
}

pub enum Appended {
    Stored(EventView),
    Duplicate(EventView),
    Ignored,
}

pub async fn append_ids(state: &AppState, a: Append, client_ids: &[String]) -> ServiceResult<Appended> {
    let thread = topics::get_thread(&state.pool, a.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let (body, _) = redact::redact_body(a.kind, &a.body, &redact::live_paths(state));
    let body_json = body.to_string();
    let fts = if a.internal { None } else { searchable_text(a.kind, &body) };
    let ts = a.ts.unwrap_or_else(now_ms);
    let new = NewEvent {
        thread_id: a.thread_id,
        topic_id: thread.topic_id,
        ts,
        kind: a.kind,
        role: a.role,
        body_json: &body_json,
        internal: a.internal,
        source_uuid: a.source_uuid.as_deref(),
        fts_text: fts.as_deref(),
    };
    let row = match crate::db::client_ids::append_ids(&state.pool, &new, client_ids).await? {
        crate::db::client_ids::Appended::Stored(row) => row,
        crate::db::client_ids::Appended::Duplicate(row) => return Ok(Appended::Duplicate(EventView::from(row))),
        crate::db::client_ids::Appended::Ignored => return Ok(Appended::Ignored),
    };
    let view = EventView::from(row);
    if !a.internal {
        state.bus.send(StreamMsg::Event { thread_id: a.thread_id, event: view.clone() });
    }
    Ok(Appended::Stored(view))
}

pub async fn claim_echo(state: &AppState, thread_id: i64, text: &str, uuid: &str) -> ServiceResult<Option<i64>> {
    let (text, _) = redact::redact("user_text", text.trim(), &redact::live_paths(state));
    let text = text.trim().replace('\t', crate::engine::TAB);
    if let Some(id) = q::with_source_uuid(&state.pool, uuid).await? {
        return Ok(Some(id));
    }
    if let Some(id) = q::claim_unconfirmed_user_text(&state.pool, thread_id, &text, uuid).await? {
        confirm_echoed(state, thread_id, &[id], false).await;
        publish_read(state, thread_id, &[id], "echo").await;
        tracing::info!(target: "applog", component = "conversation", thread = thread_id, event = id, "echo claimed");
        return Ok(Some(id));
    }
    let mut candidates = q::unclaimed_user_texts(&state.pool, thread_id, MERGED_ECHO_CANDIDATES).await?;
    candidates.reverse();
    let found = merged_run(&candidates, &text).or_else(|| respaced(&candidates, &text).map(|id| vec![id]));
    match found {
        Some(ids) => {
            let claimed = q::claim_run(&state.pool, &ids, uuid).await?;
            if claimed.is_some() {
                confirm_echoed(state, thread_id, &ids, ids.len() > 1).await;
                publish_read(state, thread_id, &ids, "echo").await;
                tracing::info!(target: "applog", component = "conversation", thread = thread_id, event = ids[0], count = ids.len(), "echo claimed");
            }
            Ok(claimed)
        }
        None => Ok(None),
    }
}

const MERGED_ECHO_CANDIDATES: i64 = 10;

/// The oldest unclaimed message that differs from the echo only in spacing: when Claude Code reads typed chunks late it takes them for a paste and wraps them in blank lines, even inside a word.
pub fn respaced(candidates: &[(i64, String)], text: &str) -> Option<i64> {
    let bare = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let wanted = bare(text);
    candidates.iter().find(|(_, t)| !wanted.is_empty() && bare(t) == wanted).map(|(id, _)| *id)
}

/// The unclaimed messages, in the order their texts appear, that one echo joins with newlines (Claude Code merges the commands it queued while busy, in its own order).
pub fn merged_run(candidates: &[(i64, String)], text: &str) -> Option<Vec<i64>> {
    fn follow(candidates: &[(i64, String)], used: &mut Vec<usize>, rest: &str) -> bool {
        for (i, (_, t)) in candidates.iter().enumerate() {
            let Some(after) = rest.strip_prefix(t.as_str()).filter(|_| !t.is_empty() && !used.contains(&i)) else { continue };
            used.push(i);
            let next = after.trim_start_matches('\n');
            if (after.is_empty() && used.len() >= 2) || (next.len() < after.len() && !next.is_empty() && follow(candidates, used, next)) {
                return true;
            }
            used.pop();
        }
        false
    }
    let mut used = Vec::new();
    follow(candidates, &mut used, text).then(|| used.iter().map(|i| candidates[*i].0).collect())
}

pub async fn publish(state: &AppState, thread_id: i64, event_id: i64, delivery: &str, error: Option<&str>) {
    if let Err(e) = events_q::set_delivery(&state.pool, event_id, delivery, error).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("delivery state write failed: {e}")).await;
    }
    state.bus.send(StreamMsg::Delivery { thread_id, event_id, state: delivery.to_string(), error: error.map(str::to_string) });
}

pub async fn publish_read(state: &AppState, thread_id: i64, ids: &[i64], by: &str) {
    match events_q::set_read(&state.pool, ids, now_ms(), by).await {
        Ok(changed) => {
            for event_id in changed {
                state.bus.send(StreamMsg::Delivery { thread_id, event_id, state: "read".to_string(), error: None });
            }
        }
        Err(e) => bugs::report(state, BugKind::DbWriteFailed, None, &format!("read state write failed: {e}")).await,
    }
}

pub async fn mark_reacted(state: &AppState, thread_id: i64, at: i64) {
    match events_q::unread_by_reaction(&state.pool, thread_id, at).await {
        Ok(ids) if !ids.is_empty() => publish_read(state, thread_id, &ids, "reaction").await,
        Ok(_) => {}
        Err(e) => bugs::report(state, BugKind::DbWriteFailed, None, &format!("read by reaction not looked up: {e}")).await,
    }
}

pub const WHY_NOT_DELIVERED: &str = "not delivered: the agent never read it";
pub const WHY_INTERRUPTED_START: &str = "not sent: you interrupted while the agent was starting";
pub const WHY_INTERRUPTED_BEFORE_READ: &str = "not sent: interrupted before the agent read it";
pub const WHY_DIALOG_OPEN: &str = "a question is open in the agent's terminal; answer it first";
pub const WHY_RESTARTED: &str = "Nier restarted before delivery";
pub const WHY_HELD_RESENT: &str = "Nier restarted; the held messages will be sent again";

/// An echo proves the agent read the message: its restart or not-delivered mark goes, and for a joined echo any failed mark does.
pub async fn confirm_echoed(state: &AppState, thread_id: i64, ids: &[i64], joined: bool) {
    match events_q::failed_with(&state.pool, ids, (!joined).then_some([WHY_RESTARTED, WHY_NOT_DELIVERED])).await {
        Ok(found) => {
            for id in found {
                publish(state, thread_id, id, "delivered", None).await;
            }
        }
        Err(e) => bugs::report(state, BugKind::DbWriteFailed, None, &format!("delivery state read failed: {e}")).await,
    }
}

#[cfg(test)]
mod merged_run_tests {
    use super::{merged_run, respaced};

    fn c(items: &[(i64, &str)]) -> Vec<(i64, String)> {
        items.iter().map(|(i, t)| (*i, t.to_string())).collect()
    }

    #[test]
    fn finds_the_first_consecutive_run() {
        let list = c(&[(1, "x"), (2, "a"), (3, "b"), (4, "c")]);
        assert_eq!(merged_run(&list, "a\nb"), Some(vec![2, 3]));
        assert_eq!(merged_run(&list, "a\nb\nc"), Some(vec![2, 3, 4]));
    }

    #[test]
    fn the_parts_may_come_in_any_order_and_be_separated_by_any_number_of_newlines() {
        let list = c(&[(1, "a"), (2, "b"), (3, "c")]);
        assert_eq!(merged_run(&list, "b\na"), Some(vec![2, 1]));
        assert_eq!(merged_run(&list, "c\n\n\na\nb"), Some(vec![3, 1, 2]));
        let paragraphs = c(&[(1, "one\n\ntwo"), (2, "three")]);
        assert_eq!(merged_run(&paragraphs, "three\n\n\none\n\ntwo"), Some(vec![2, 1]));
    }

    #[test]
    fn blank_lines_put_inside_a_message_do_not_hide_it() {
        let list = c(&[(1, "other"), (2, "review when you work"), (3, "review when you work")]);
        assert_eq!(respaced(&list, "review when\n\n\n you work"), Some(2));
        assert_eq!(respaced(&list, "review when you wo\n\n\nrk"), Some(2));
        assert_eq!(respaced(&list, "review when you"), None);
        assert_eq!(respaced(&c(&[(1, "")]), " "), None);
    }

    #[test]
    fn a_single_text_a_missing_part_or_a_glued_part_does_not_match() {
        let list = c(&[(1, "a"), (2, "b")]);
        assert_eq!(merged_run(&list, "a"), None);
        assert_eq!(merged_run(&list, "a\nc"), None);
        assert_eq!(merged_run(&list, "a\na"), None);
        assert_eq!(merged_run(&list, "ab"), None);
        assert_eq!(merged_run(&list, "a\n"), None);
        assert_eq!(merged_run(&[], "a\nb"), None);
        assert_eq!(merged_run(&c(&[(1, ""), (2, "a")]), "a\n"), None);
    }
}

pub const HISTORY_HIT_CHARS: usize = 2000;
pub const HISTORY_EVENT_CHARS: usize = 8000;

#[derive(Clone, Debug, Serialize)]
pub struct HistoryHit {
    pub event_id: i64,
    pub seq: i64,
    pub ts: i64,
    pub when: String,
    pub kind: String,
    pub text: String,
}

pub fn format_utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", rem / 3600, (rem % 3600) / 60)
}

fn hit_of(row: EventRow, max_chars: usize) -> HistoryHit {
    let body: Value = serde_json::from_str(&row.body_json).unwrap_or(Value::Null);
    let text = searchable_text(&row.kind, &body).unwrap_or_default();
    HistoryHit { event_id: row.id, seq: row.seq, ts: row.ts, when: format_utc(row.ts), kind: row.kind, text: crate::services::transcripts::clip_chars(&text, max_chars) }
}

pub async fn history_search(state: &AppState, query: &str, limit: Option<i64>, topic_id: i64) -> ServiceResult<Vec<HistoryHit>> {
    let mut out = Vec::new();
    for hit in search_scoped(state, query, limit, Some(topic_id), true).await? {
        if let Some(row) = q::get(&state.pool, hit.event_id).await? {
            out.push(hit_of(row, HISTORY_HIT_CHARS));
        }
    }
    out.sort_by_key(|h| (h.ts, h.event_id));
    Ok(out)
}

pub async fn history_event(state: &AppState, event_id: i64, topic_id: i64) -> ServiceResult<HistoryHit> {
    let row = q::get(&state.pool, event_id).await?.ok_or(ServiceError::NotFound)?;
    let thread = topics::get_thread(&state.pool, row.thread_id).await?.ok_or(ServiceError::NotFound)?;
    if thread.topic_id != topic_id || row.internal || q::is_rewound(&state.pool, event_id).await? {
        return Err(ServiceError::NotFound);
    }
    Ok(hit_of(row, HISTORY_EVENT_CHARS))
}

pub async fn page(state: &AppState, thread_id: i64, before_seq: Option<i64>, limit: Option<i64>) -> ServiceResult<Vec<EventView>> {
    topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let limit = limit.unwrap_or(50).clamp(1, 200);
    views(state, q::visible_page(&state.pool, thread_id, before_seq, limit).await?).await
}

pub async fn search(state: &AppState, query: &str, limit: Option<i64>, topic_id: Option<i64>) -> ServiceResult<Vec<SearchHit>> {
    search_scoped(state, query, limit, topic_id, false).await
}

async fn search_scoped(state: &AppState, query: &str, limit: Option<i64>, topic_id: Option<i64>, live_only: bool) -> ServiceResult<Vec<SearchHit>> {
    let Some(expr) = match_expression(query) else { return Ok(Vec::new()) };
    let limit = limit.unwrap_or(20).clamp(1, 100);
    Ok(q::search(&state.pool, &expr, topic_id, limit, live_only).await?)
}

pub fn prefix_expression(q: &str) -> Option<String> {
    let terms: Vec<String> = q.split_whitespace().map(|w| format!("\"{}\"*", w.replace('"', "\"\""))).collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

fn like_terms(q: &str) -> String {
    let terms: Vec<String> = q.split_whitespace().map(|w| w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")).collect();
    Value::from(terms).to_string()
}

/// Topic names and goals, then session titles and first messages, newest first, then messages by relevance; private topics never.
pub async fn search_all(state: &AppState, query: &str, limit: Option<i64>) -> ServiceResult<Vec<AllHit>> {
    let query = query.trim();
    if query.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let Some(expr) = prefix_expression(query) else { return Ok(Vec::new()) };
    let limit = limit.unwrap_or(20).clamp(1, 100);
    let like = like_terms(query);
    let mut hits = crate::db::search_all::topics(&state.pool, &like, limit).await?;
    hits.extend(crate::db::search_all::sessions(&state.pool, &like, limit).await?);
    let mut seen = std::collections::HashSet::new();
    hits.extend(crate::db::search_all::messages(&state.pool, &expr, limit * 3).await?.into_iter().filter(|h| seen.insert((h.thread_id, h.snippet.clone()))));
    hits.truncate(limit as usize);
    Ok(hits)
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
    fn utc_text_of_a_unix_millisecond_time() {
        assert_eq!(format_utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_utc(1_796_032_800_000), "2026-11-30 10:00 UTC");
        assert_eq!(format_utc(1_709_251_199_999), "2024-02-29 23:59 UTC");
    }

    #[test]
    fn only_text_kinds_are_searchable() {
        assert_eq!(searchable_text("user_text", &serde_json::json!({"text": "hi"})).unwrap(), "hi");
        assert!(searchable_text("tool_call", &serde_json::json!({"text": "hi"})).is_none());
        assert!(searchable_text("user_text", &serde_json::json!({"text": ""})).is_none());
    }
}
