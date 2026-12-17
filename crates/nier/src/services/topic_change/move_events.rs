use crate::AppState;
use crate::db::agent::AppliedRow;
use crate::db::sort::{self as sq, EventSnap, EventsBack, EventsMove, ItemSnap};
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::db::agent::NewApplied;
use crate::db::now_ms;
use crate::services::bootstrap::MoveNote;
use crate::services::change_log::{after_json, busy};
use crate::services::ports::{WorkerControl, not_stopped};
use crate::services::topic_change::ChangeOut;
use crate::services::topic_change::split::plural;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

fn marks(events: &[i64], count: usize, back: bool, source: (&crate::db::topics::ThreadRow, &str), target: (&crate::db::topics::ThreadRow, &str)) -> ServiceResult<(String, String)> {
    let note = |dir: &str, other: (&crate::db::topics::ThreadRow, &str)| MoveNote { dir: dir.into(), back, other_thread: other.0.id, other_title: other.0.title.clone(), other_topic: other.1.to_string(), first_event: events[0], last_event: events[events.len() - 1], count, text: format!("{} moved {}", plural(count, "message"), dir) };
    let (source_dir, target_dir) = if back { ("in", "out") } else { ("out", "in") };
    let json = |n: MoveNote| serde_json::to_string(&n).map_err(|e| ServiceError::Internal(e.to_string()));
    Ok((json(note(source_dir, target))?, json(note(target_dir, source))?))
}

pub const ACTION: &str = "move_events";

#[derive(Debug, Serialize, Deserialize)]
struct MoveBefore {
    source_thread: i64,
    target_thread: i64,
    events: Vec<EventSnap>,
    source_read_seq: i64,
    target_read_seq: i64,
    target_archived: bool,
    items: Vec<ItemSnap>,
}

async fn ensure_free(state: &AppState, thread_id: i64, title: &str) -> ServiceResult<()> {
    if state.lanes.busy(thread_id) {
        return Err(ServiceError::Conflict(format!("the thread {title} is receiving a message; move the messages when it is idle")));
    }
    if busy(state, thread_id) {
        return Err(ServiceError::Conflict(format!("the thread {title} is working; move the messages when it is idle")));
    }
    if crate::db::pending::count_open_for_thread(&state.pool, thread_id).await? > 0 {
        return Err(ServiceError::Conflict(format!("the thread {title} waits for an answer; answer it first")));
    }
    Ok(())
}

fn change_out(id: Option<i64>, dry_run: bool, topic_id: i64, summary: String, plan: Vec<String>) -> ChangeOut {
    let hint = match id {
        Some(id) => format!("undo with POST /api/agent/undo/{id} (dry_run false to apply)"),
        None => "nothing changed yet; send dry_run false to apply".to_string(),
    };
    ChangeOut { id, dry_run, changed: true, action: ACTION.into(), topic_id: Some(topic_id), summary, plan, hint: Some(hint), transcript_ids: Vec::new() }
}

pub async fn apply(state: &AppState, thread_id: i64, from_event: i64, to_event: Option<i64>, to_thread: i64, actor: &str, dry_run: bool) -> ServiceResult<ChangeOut> {
    let source = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let target = tq::get_thread(&state.pool, to_thread).await?.ok_or(ServiceError::NotFound)?;
    if target.id == source.id {
        return Err(ServiceError::BadRequest("the messages are already in that thread".into()));
    }
    let source_topic = tq::get_topic(&state.pool, source.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let target_topic = tq::get_topic(&state.pool, target.topic_id).await?.ok_or(ServiceError::NotFound)?;
    if target_topic.state == "archived" {
        return Err(ServiceError::Conflict(format!("the topic {} of the target thread is archived", target_topic.name)));
    }
    if target.state == "done" {
        return Err(ServiceError::Conflict(format!("the thread {} is done", target.title)));
    }
    let events = sq::range_events(&state.pool, source.id, from_event, to_event).await?;
    if events.first().map(|e| e.id) != Some(from_event) || to_event.is_some_and(|to| events.last().map(|e| e.id) != Some(to)) {
        return Err(ServiceError::BadRequest("the message range is not a span of that thread".into()));
    }
    let ids: Vec<i64> = events.iter().map(|e| e.id).collect();
    if sq::holds_reset(&state.pool, &ids).await? {
        return Err(ServiceError::BadRequest("the span holds a clear or a rewind of the conversation; pick a span without one".into()));
    }
    if source_topic.kind == "chat" && !sq::keeps_a_message(&state.pool, source.id, &ids).await? {
        return Err(ServiceError::BadRequest("Chat keeps its conversation; move a part of it, not all of it".into()));
    }
    ensure_free(state, source.id, &source.title).await?;
    ensure_free(state, target.id, &target.title).await?;
    let items = sq::item_snaps_of_events(&state.pool, source.id, &ids).await?;
    let n = plural(events.len(), "event");
    let mut plan = vec![format!("move {n} of {} ({}) after the last message of {} ({})", source.title, source_topic.name, target.title, target_topic.name)];
    if !items.is_empty() {
        plan.push(format!("move {} made from those messages to {}", plural(items.len(), "item"), target.title));
    }
    if target.archived {
        plan.push(format!("unarchive the thread {} of {}", target.title, target_topic.name));
    }
    plan.push(format!("the workers of {} and {} restart with a handoff", source.title, target.title));
    if dry_run {
        return Ok(change_out(None, true, source_topic.id, format!("moves {n} from {} to {}", source.title, target.title), plan));
    }
    let source_read_seq = sq::read_seq(&state.pool, source.id).await?;
    let target_read_seq = sq::read_seq(&state.pool, target.id).await?;
    let target_was_read = target_read_seq >= sq::max_seq(&state.pool, target.id).await?;
    let read_count = events.iter().filter(|e| e.seq <= source_read_seq).count() as i64;
    for t in [source.id, target.id] {
        state.stop_thread(t).await.map_err(|e| not_stopped("a worker of the move", e))?;
    }
    ensure_free(state, source.id, &source.title).await?;
    ensure_free(state, target.id, &target.title).await?;
    let _guard = state.workers.start_lock.lock().await;
    if state.workers.get(source.id).is_some() || state.workers.get(target.id).is_some() {
        return Err(ServiceError::Conflict("a worker started during the move; try again".into()));
    }
    let (source_mark, target_mark) = marks(&ids, ids.len(), false, (&source, &source_topic.name), (&target, &target_topic.name))?;
    let item_ids: Vec<i64> = items.iter().map(|i| i.id).collect();
    let before = MoveBefore { source_thread: source.id, target_thread: target.id, events, source_read_seq, target_read_seq, target_archived: target.archived, items };
    let summary = format!("moved {n} from {} to {}", source.title, target.title);
    let mut touched = vec![source_topic.id];
    if target_topic.id != source_topic.id {
        touched.push(target_topic.id);
    }
    let before_json = serde_json::to_string(&before).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let after_json = after_json(&summary, touched)?;
    let applied = NewApplied { proposal_id: None, action: ACTION, topic_id: Some(source_topic.id), target: Some(&target.title), before_json: &before_json, after_json: &after_json, actor, now: now_ms() };
    let id = sq::move_events(&state.pool, &EventsMove { source_thread: source.id, target_thread: target.id, target_topic: target_topic.id, events: &before.events, items: &item_ids, unarchive: target.archived, read_count, target_was_read, source_mark: &source_mark, target_mark: &target_mark, now: now_ms(), applied }).await?.ok_or_else(|| ServiceError::Conflict("the messages changed during the move; nothing moved".into()))?;
    state.bus.send(crate::services::stream::StreamMsg::Topics);
    Ok(change_out(Some(id), false, source_topic.id, summary, plan))
}

pub async fn undo(state: &AppState, row: &AppliedRow, dry_run: bool, changes: &mut Vec<String>) -> ServiceResult<()> {
    let b: MoveBefore = serde_json::from_str(&row.before_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))?;
    let source = tq::get_thread(&state.pool, b.source_thread).await?.ok_or(ServiceError::NotFound)?;
    let target = tq::get_thread(&state.pool, b.target_thread).await?.ok_or(ServiceError::NotFound)?;
    let here: HashSet<i64> = sq::event_snaps(&state.pool, &[target.id]).await?.iter().map(|e| e.id).collect();
    if b.events.iter().any(|e| !here.contains(&e.id)) {
        return Err(ServiceError::Conflict("a moved message left the thread since the move; undo refused".into()));
    }
    let ids: Vec<i64> = b.events.iter().map(|e| e.id).collect();
    let last = sq::max_seq_of(&state.pool, target.id, &ids).await?.ok_or_else(|| ServiceError::Internal("moved events not found".into()))?;
    if sq::has_messages_after(&state.pool, target.id, last).await? {
        return Err(ServiceError::Conflict("the thread the messages went to has new messages since the move; undo refused".into()));
    }
    if sq::seqs_taken(&state.pool, source.id, &b.events).await? {
        return Err(ServiceError::Conflict("the thread the messages came from has new messages since the move; undo refused".into()));
    }
    let now = sq::item_snaps_of_events(&state.pool, target.id, &ids).await?;
    if b.items.iter().any(|i| !now.iter().any(|n| n.id == i.id && n.thread_id == Some(target.id) && n.topic_id == Some(target.topic_id))) {
        return Err(ServiceError::Conflict("an item of the moved messages changed place since the move; undo refused".into()));
    }
    ensure_free(state, source.id, &source.title).await?;
    ensure_free(state, target.id, &target.title).await?;
    changes.push(format!("put {} back in {}", plural(b.events.len(), "event"), source.title));
    if !b.items.is_empty() {
        changes.push(format!("move {} back to {}", plural(b.items.len(), "item"), source.title));
    }
    if b.target_archived {
        changes.push(format!("archive the thread {} again", target.title));
    }
    if dry_run {
        return Ok(());
    }
    for t in [source.id, target.id] {
        state.stop_thread(t).await.map_err(|e| not_stopped("a worker of the move", e))?;
    }
    let source_topic = tq::get_topic(&state.pool, source.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let target_topic = tq::get_topic(&state.pool, target.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let (source_mark, target_mark) = marks(&ids, ids.len(), true, (&source, &source_topic.name), (&target, &target_topic.name))?;
    sq::move_events_undo(&state.pool, &EventsBack { source_mark: &source_mark, target_mark: &target_mark, now: now_ms(), source_topic: source.topic_id, source_thread: source.id, source_read_seq: b.source_read_seq, target_thread: target.id, target_read_seq: b.target_read_seq, rearchive: b.target_archived, events: &b.events, items: &b.items }).await?;
    Ok(())
}
