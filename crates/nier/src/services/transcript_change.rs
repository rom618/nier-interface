use crate::AppState;
use crate::db::agent::AppliedRow;
use crate::db::events as events_q;
use crate::db::now_ms;
use crate::db::topics as topics_q;
use crate::db::transcripts::{self as q, TranscriptRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent::{clamp_limit, resolve_topic};
use crate::services::{topic_change, transcripts};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use utoipa::ToSchema;

const REASON_MAX: usize = 200;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AgentTranscript {
    pub id: i64,
    pub engine: String,
    pub session_id: String,
    pub origin: String,
    pub state: String,
    pub cull_reason: Option<String>,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub start_cwd: Option<String>,
    pub started: i64,
    pub ended: Option<i64>,
    pub title: Option<String>,
    pub user_msgs: i64,
    pub bytes: i64,
    pub first_user: Vec<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct TranscriptChangeOut {
    pub id: Option<i64>,
    pub dry_run: bool,
    pub changed: bool,
    pub action: String,
    pub transcript_ids: Vec<i64>,
    pub summary: String,
    pub plan: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RowSnap {
    id: i64,
    state: String,
    cull_reason: Option<String>,
    topic_id: Option<i64>,
    thread_id: Option<i64>,
    imported_offset: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Before {
    rows: Vec<RowSnap>,
}

fn view(r: TranscriptRow) -> AgentTranscript {
    let first_user = r.first_user.as_deref().and_then(|j| serde_json::from_str::<Vec<String>>(j).ok()).unwrap_or_default();
    AgentTranscript { id: r.id, engine: r.engine, session_id: r.session_id, origin: r.origin, state: r.state, cull_reason: r.cull_reason, topic_id: r.topic_id, thread_id: r.thread_id, start_cwd: r.start_cwd, started: r.started, ended: r.ended, title: r.title, user_msgs: r.user_msgs, bytes: r.bytes, first_user }
}

fn group_matches(row: &TranscriptRow, group: &str) -> bool {
    row.start_cwd.as_deref().unwrap_or("") == group || crate::services::sort_sessions::key_of(row.start_cwd.as_deref()) == group
}

pub async fn list(state: &AppState, topic: Option<&str>, state_filter: Option<&str>, group: Option<&str>, limit: Option<usize>) -> ServiceResult<Vec<AgentTranscript>> {
    if state_filter.is_some_and(|s| !matches!(s, "linked" | "unsorted" | "culled" | "private" | "job")) {
        return Err(ServiceError::BadRequest("state must be one of linked, unsorted, culled, private, job".into()));
    }
    let topic_id = match topic {
        Some(t) => Some(resolve_topic(state, t).await?.id),
        None => None,
    };
    let rows = q::all(&state.pool).await?;
    Ok(rows
        .into_iter()
        .filter(|r| r.parent_id.is_none())
        .filter(|r| state_filter.is_none_or(|s| r.state == s))
        .filter(|r| topic_id.is_none_or(|t| r.topic_id == Some(t)))
        .filter(|r| group.is_none_or(|g| group_matches(r, g)))
        .take(clamp_limit(limit))
        .map(view)
        .collect())
}

pub async fn scan(state: &AppState, dry_run: bool) -> ServiceResult<transcripts::ScanReport> {
    transcripts::scan(state, dry_run).await
}

fn snap(r: &TranscriptRow) -> RowSnap {
    RowSnap { id: r.id, state: r.state.clone(), cull_reason: r.cull_reason.clone(), topic_id: r.topic_id, thread_id: r.thread_id, imported_offset: r.imported_offset }
}

async fn with_children(state: &AppState, ids: &[i64]) -> ServiceResult<Vec<TranscriptRow>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        let row = q::get(&state.pool, *id).await?.ok_or(ServiceError::NotFound)?;
        if row.parent_id.is_some() {
            return Err(ServiceError::BadRequest("a subagent transcript follows its parent; use the parent id".into()));
        }
        if row.origin != "terminal" {
            return Err(ServiceError::Conflict("a Nier session belongs to its thread and is not moved".into()));
        }
        if matches!(row.state.as_str(), "private" | "job") {
            return Err(ServiceError::BadRequest(format!("a {} session is never moved", row.state)));
        }
        let children = q::children(&state.pool, row.id).await?;
        if seen.insert(row.id) {
            out.push(row);
        }
        for c in children {
            if seen.insert(c.id) {
                out.push(c);
            }
        }
    }
    Ok(out)
}

fn out(dry_run: bool, id: Option<i64>, changed: bool, action: &str, ids: Vec<i64>, summary: String, plan: Vec<String>) -> TranscriptChangeOut {
    let hint = match (dry_run, id) {
        (true, _) if changed => Some("nothing changed yet; send dry_run false to apply".to_string()),
        (false, Some(id)) => Some(format!("undo with POST /api/agent/undo/{id} (dry_run false to apply)")),
        _ => None,
    };
    TranscriptChangeOut { id, dry_run, changed, action: action.into(), transcript_ids: ids, summary, plan, hint }
}

async fn detach_events(state: &AppState, row: &TranscriptRow) -> ServiceResult<()> {
    events_q::delete_of_transcript(&state.pool, row.id).await?;
    q::advance_offset(&state.pool, row.id, q::mirror_seed_end(&state.pool, row.id).await?.unwrap_or(0)).await?;
    Ok(())
}

pub async fn record_mirror(state: &AppState, row: &TranscriptRow, culled: bool) -> ServiceResult<()> {
    let before = Before { rows: vec![snap(row)] };
    let (action, summary) = if culled {
        ("cull_session", format!("culled session {}: a mirror made by agent-resume", row.id))
    } else {
        ("trim_mirror", format!("session {}: the mirrored seed is dropped, only turns added after it stay", row.id))
    };
    topic_change::record_external(state, None, action, None, &before, &summary, vec![], "scan", None).await?;
    Ok(())
}

pub async fn attach(state: &AppState, ids: &[i64], topic_ref: &str, thread_ref: Option<&str>, actor: &str, dry_run: bool) -> ServiceResult<TranscriptChangeOut> {
    attach_with(state, ids, topic_ref, thread_ref, actor, None, dry_run).await
}

async fn resolve_thread(state: &AppState, topic_id: i64, thread_ref: Option<&str>) -> ServiceResult<(i64, Option<String>)> {
    let Some(r) = thread_ref else {
        let id = q::first_thread(&state.pool, topic_id).await?.ok_or_else(|| ServiceError::BadRequest("the topic has no thread".into()))?;
        return Ok((id, None));
    };
    let threads = topics_q::threads_of_topic(&state.pool, topic_id).await?;
    if let Ok(id) = r.trim().parse::<i64>()
        && let Some(t) = threads.iter().find(|t| t.id == id)
    {
        return Ok((t.id, Some(t.title.clone())));
    }
    let named: Vec<_> = threads.iter().filter(|t| t.title == r).collect();
    match named.as_slice() {
        [] => Err(ServiceError::NotFound),
        [t] => Ok((t.id, Some(t.title.clone()))),
        many => Err(ServiceError::Conflict(format!("several threads are titled {r}: ids {}", many.iter().map(|t| t.id.to_string()).collect::<Vec<_>>().join(", ")))),
    }
}

pub async fn attach_with(state: &AppState, ids: &[i64], topic_ref: &str, thread_ref: Option<&str>, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<TranscriptChangeOut> {
    let topic = resolve_topic(state, topic_ref).await?;
    let (thread, thread_title) = resolve_thread(state, topic.id, thread_ref).await?;
    let rows: Vec<TranscriptRow> = with_children(state, ids).await?.into_iter().filter(|r| !(r.state == "linked" && r.thread_id == Some(thread))).collect();
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let mains = rows.iter().filter(|r| r.parent_id.is_none()).count();
    if rows.is_empty() {
        return Ok(out(dry_run, None, false, "attach_session", ids, format!("already attached to {}", topic.name), vec![]));
    }
    let summary = format!("attached {mains} session(s) to {}", topic.name);
    let target = match &thread_title {
        Some(t) => format!("thread {t} of {}", topic.name),
        None => format!("the first thread of {}", topic.name),
    };
    let plan = vec![format!("link {mains} session(s) (and their subagents) to {target}"), "import their events once the files are 10 minutes old".to_string()];
    if dry_run {
        return Ok(out(true, None, true, "attach_session", ids, summary, plan));
    }
    let paths = transcripts::private_forms(state)?;
    let before = Before { rows: rows.iter().map(snap).collect() };
    for r in &rows {
        detach_events(state, r).await?;
        q::link(&state.pool, r.id, topic.id, thread).await?;
    }
    let now = now_ms();
    for id in &ids {
        if let Some(fresh) = q::get(&state.pool, *id).await? {
            transcripts::import(state, &fresh, now, &paths).await?;
        }
    }
    let applied = topic_change::record_external(state, Some(topic.id), "attach_session", Some(&topic.name), &before, &summary, vec![topic.id], actor, proposal_id).await?;
    Ok(out(false, Some(applied), true, "attach_session", ids, summary, plan))
}

pub async fn attach_group(state: &AppState, group: &str, topic_ref: &str, thread_ref: Option<&str>, actor: &str, dry_run: bool) -> ServiceResult<TranscriptChangeOut> {
    let ids: Vec<i64> = q::list_by_state(&state.pool, "unsorted", 100_000).await?.into_iter().filter(|r| r.parent_id.is_none() && r.origin == "terminal" && group_matches(r, group)).map(|r| r.id).collect();
    if ids.is_empty() {
        return Err(ServiceError::NotFound);
    }
    attach(state, &ids, topic_ref, thread_ref, actor, dry_run).await
}

fn culled_by(actor: &str) -> &'static str {
    if actor.starts_with("agent:") { "agent" } else { "person" }
}

pub async fn cull(state: &AppState, id: i64, reason: &str, actor: &str, dry_run: bool) -> ServiceResult<TranscriptChangeOut> {
    cull_many(state, &[id], reason, actor, None, dry_run).await
}

pub async fn cull_many(state: &AppState, ids: &[i64], reason: &str, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<TranscriptChangeOut> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > REASON_MAX {
        return Err(ServiceError::BadRequest(format!("reason must be 1 to {REASON_MAX} characters")));
    }
    let rows = with_children(state, ids).await?;
    let rows: Vec<TranscriptRow> = rows.into_iter().filter(|r| r.state != "culled").collect();
    let touched: Vec<i64> = rows.iter().map(|r| r.id).collect();
    if rows.is_empty() {
        return Ok(out(dry_run, None, false, "cull_session", touched, "session is already culled".into(), vec![]));
    }
    let mains = rows.iter().filter(|r| r.parent_id.is_none()).count();
    let summary = if mains == 1 { format!("culled session {}: {reason}", rows[0].id) } else { format!("culled {mains} sessions: {reason}") };
    let ids = touched;
    let plan = vec![format!("mark {} transcript row(s) culled and delete their imported events", rows.len())];
    if dry_run {
        return Ok(out(true, None, true, "cull_session", ids, summary, plan));
    }
    let before = Before { rows: rows.iter().map(snap).collect() };
    for r in &rows {
        detach_events(state, r).await?;
        q::set_state(&state.pool, r.id, "culled", Some(reason), None, None).await?;
        q::set_culled_by(&state.pool, r.id, culled_by(actor)).await?;
    }
    let applied = topic_change::record_external(state, None, "cull_session", None, &before, &summary, vec![], actor, proposal_id).await?;
    Ok(out(false, Some(applied), true, "cull_session", ids, summary, plan))
}

pub async fn undo(state: &AppState, row: &AppliedRow, dry_run: bool, changes: &mut Vec<String>) -> ServiceResult<()> {
    let before: Before = serde_json::from_str(&row.before_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))?;
    let attach = row.action == "attach_session";
    if !attach {
        for s in &before.rows {
            if q::raw_deleted(&state.pool, s.id).await? {
                return Err(ServiceError::Conflict("undo refused: the raw files of a culled session were deleted after 30 days; the session cannot come back".into()));
            }
        }
    }
    for s in &before.rows {
        let cur = q::get(&state.pool, s.id).await?.ok_or(ServiceError::NotFound)?;
        let still = if attach { cur.state == "linked" && cur.topic_id == row.topic_id } else { cur.state == "culled" };
        if !still {
            return Err(ServiceError::Conflict("a session was moved or changed since; undo refused".into()));
        }
    }
    if attach {
        changes.push(format!("detach {} transcript row(s), delete their imported events, restore their earlier state", before.rows.len()));
    } else {
        changes.push(format!("restore {} culled transcript row(s) to their earlier state", before.rows.len()));
    }
    if dry_run {
        return Ok(());
    }
    for s in &before.rows {
        events_q::delete_of_transcript(&state.pool, s.id).await?;
        q::set_state(&state.pool, s.id, &s.state, s.cull_reason.as_deref(), s.topic_id, s.thread_id).await?;
        q::advance_offset(&state.pool, s.id, 0).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cwd: Option<&str>) -> TranscriptRow {
        TranscriptRow { id: 1, engine: "pi".into(), session_id: "s".into(), agent_id: String::new(), parent_id: None, path: String::new(), start_cwd: cwd.map(str::to_string), origin: "terminal".into(), state: "unsorted".into(), cull_reason: None, topic_id: None, thread_id: None, started: 0, ended: None, title: None, user_msgs: 0, bytes: 0, first_user: Some("[\"a\"]".into()), imported_offset: 0, scanned: 0 }
    }

    #[test]
    fn group_is_the_start_cwd_and_empty_means_none() {
        assert!(group_matches(&row(Some("/x/y")), "/x/y"));
        assert!(!group_matches(&row(Some("/x/y")), "/x"));
        assert!(group_matches(&row(None), ""));
    }

    #[test]
    fn view_parses_first_user_and_drops_the_path() {
        let v = view(row(Some("/x")));
        assert_eq!(v.first_user, vec!["a".to_string()]);
        assert!(!serde_json::to_string(&v).unwrap().contains("\"path\""));
    }

    #[test]
    fn outputs_carry_the_undo_hint_only_when_applied() {
        assert!(out(false, Some(3), true, "attach_session", vec![1], "s".into(), vec![]).hint.unwrap().contains("/undo/3"));
        assert!(out(true, None, true, "attach_session", vec![1], "s".into(), vec![]).hint.unwrap().contains("dry_run false"));
        assert!(out(true, None, false, "attach_session", vec![1], "s".into(), vec![]).hint.is_none());
    }
}
