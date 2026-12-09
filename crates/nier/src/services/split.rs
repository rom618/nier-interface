use crate::AppState;
use crate::db::agent::AppliedRow;
use crate::db::now_ms;
use crate::db::sort::{self as sq, EventSnap, SplitPartRows, SplitUndo, ThreadSnap};
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_change::{busy, carry_handoff, record_external};
use crate::services::{slots, topic_files, topics, workers};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use utoipa::ToSchema;

#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct SplitRange {
    pub thread_id: i64,
    pub from_event: i64,
    #[serde(default)]
    pub to_event: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct SplitPart {
    pub name: String,
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub threads: Vec<i64>,
    #[serde(default)]
    pub range: Option<SplitRange>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SplitTopic {
    pub topic_id: i64,
    pub name: String,
    pub thread_id: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SplitOut {
    pub id: Option<i64>,
    pub dry_run: bool,
    pub summary: String,
    pub plan: Vec<String>,
    pub topics: Vec<SplitTopic>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SplitBefore {
    source_state: String,
    threads: Vec<ThreadSnap>,
    moved: Vec<i64>,
    events: Vec<EventSnap>,
    read_seqs: Vec<(i64, i64)>,
    created_topics: Vec<i64>,
    created_threads: Vec<i64>,
    range_threads: Vec<i64>,
}

struct Planned {
    name: String,
    goal: Option<String>,
    threads: Vec<i64>,
    range: Vec<EventSnap>,
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

async fn ensure_free(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    if busy(state, thread_id) {
        return Err(ServiceError::Conflict("a thread of the split is working; split when it is idle".into()));
    }
    if crate::db::pending::count_open_for_thread(&state.pool, thread_id).await? > 0 {
        return Err(ServiceError::Conflict("a thread of the split waits for an answer; answer it first".into()));
    }
    Ok(())
}

pub async fn apply(state: &AppState, source_id: i64, parts: Vec<SplitPart>, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<SplitOut> {
    let source = tq::get_topic(&state.pool, source_id).await?.ok_or(ServiceError::NotFound)?;
    if source.state == "archived" {
        return Err(ServiceError::Conflict(format!("{} is archived", source.name)));
    }
    if parts.is_empty() {
        return Err(ServiceError::BadRequest("a split needs at least one part".into()));
    }
    let threads = tq::threads_of_topic(&state.pool, source.id).await?;
    let mut names = HashSet::new();
    let mut moved = HashSet::new();
    let mut ranged = HashSet::new();
    let mut planned = Vec::new();
    for p in parts {
        let name = topics::valid_name(&p.name)?;
        if !names.insert(name.to_lowercase()) {
            return Err(ServiceError::BadRequest(format!("two parts are named {name}")));
        }
        if tq::get_topic_by_name(&state.pool, &name).await?.is_some() {
            return Err(ServiceError::Conflict(format!("a topic named {name} exists")));
        }
        for t in &p.threads {
            if !threads.iter().any(|x| x.id == *t) {
                return Err(ServiceError::BadRequest(format!("thread {t} is not in {}", source.name)));
            }
            if !moved.insert(*t) {
                return Err(ServiceError::BadRequest(format!("thread {t} is in two parts")));
            }
            ensure_free(state, *t).await?;
        }
        let range = match &p.range {
            Some(r) => {
                if !threads.iter().any(|x| x.id == r.thread_id) {
                    return Err(ServiceError::BadRequest(format!("thread {} is not in {}", r.thread_id, source.name)));
                }
                if !ranged.insert(r.thread_id) {
                    return Err(ServiceError::BadRequest("one thread gives messages to one part only".into()));
                }
                let events = sq::range_events(&state.pool, r.thread_id, r.from_event, r.to_event).await?;
                if events.first().map(|e| e.id) != Some(r.from_event) || r.to_event.is_some_and(|to| events.last().map(|e| e.id) != Some(to)) {
                    return Err(ServiceError::BadRequest("the message range is not a span of that thread".into()));
                }
                ensure_free(state, r.thread_id).await?;
                events
            }
            None => Vec::new(),
        };
        planned.push(Planned { name, goal: p.goal.map(|g| g.trim().to_string()).filter(|g| !g.is_empty()), threads: p.threads, range });
    }
    if let Some(t) = ranged.iter().find(|t| moved.contains(*t)) {
        return Err(ServiceError::BadRequest(format!("thread {t} cannot both move and give messages")));
    }
    let emptied = threads.iter().all(|t| moved.contains(&t.id));
    if emptied && source.kind == "chat" {
        return Err(ServiceError::BadRequest("Chat keeps its conversation; split a message range out of it instead".into()));
    }
    let title = |id: i64| threads.iter().find(|t| t.id == id).map(|t| t.title.clone()).unwrap_or_default();
    let mut plan = Vec::new();
    for p in &planned {
        plan.push(match &p.goal {
            Some(g) => format!("create the task topic {} (goal: {g})", p.name),
            None => format!("create the task topic {}", p.name),
        });
        for t in &p.threads {
            let items = sq::item_ids_of_thread(&state.pool, *t).await?.len();
            plan.push(format!("move the thread {} with {} into {}", title(*t), plural(items, "item"), p.name));
        }
        if let Some(first) = p.range.first() {
            plan.push(format!("move {} of {} into a new thread of {}", plural(p.range.len(), "message"), title(first.thread_id), p.name));
        }
    }
    if emptied {
        plan.push(format!("archive {}: no thread stays there, its slot goes to {}", source.name, planned[0].name));
    }
    let restarted: Vec<String> = moved.iter().chain(ranged.iter()).map(|t| title(*t)).collect();
    if !restarted.is_empty() {
        plan.push(format!("the workers of {} restart with a handoff", restarted.join(", ")));
    }
    let list = planned.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
    let threads_moved = moved.len();
    let messages: usize = planned.iter().map(|p| p.range.len()).sum();
    let mut detail = Vec::new();
    if threads_moved > 0 {
        detail.push(format!("{} moved", plural(threads_moved, "thread")));
    }
    if messages > 0 {
        detail.push(format!("{} moved", plural(messages, "message")));
    }
    let tail = if detail.is_empty() { String::new() } else { format!("; {}", detail.join(", ")) };
    if dry_run {
        let summary = if planned.len() == 1 { format!("creates the topic {list}{tail}") } else { format!("creates {} topics: {list}{tail}", planned.len()) };
        return Ok(SplitOut { id: None, dry_run, summary, plan, topics: Vec::new() });
    }
    let snaps = sq::thread_snaps(&state.pool, source.id).await?;
    let mut read_seqs = Vec::new();
    for t in &ranged {
        read_seqs.push((*t, sq::read_seq(&state.pool, *t).await?));
    }
    for t in moved.iter().chain(ranged.iter()) {
        workers::retire_thread(state, *t).await;
        if state.workers.get(*t).is_some() {
            return Err(ServiceError::Conflict("a worker of the split could not be stopped".into()));
        }
    }
    let rows: Vec<SplitPartRows> = planned.iter().map(|p| SplitPartRows { name: p.name.clone(), goal: p.goal.clone(), threads: p.threads.clone(), range: p.range.iter().map(|e| e.id).collect() }).collect();
    let sources: Vec<i64> = ranged.iter().copied().collect();
    let (made, archived) = sq::split_apply(&state.pool, source.id, &sources, &rows, &state.config.topics_dir, state.config.permission_judge.new_topic_mode(), now_ms()).await?;
    for (m, p) in made.iter().zip(&planned) {
        topic_files::ensure_layout(&topic_files::Areas::of(&state.config, m.topic_id, &m.folder)).map_err(|e| ServiceError::Internal(format!("create folder: {e}")))?;
        for t in &p.threads {
            carry_handoff(Path::new(&source.folder), Path::new(&m.folder), *t);
        }
    }
    if archived {
        slots::hand_over(state, source.id, made[0].topic_id).await?;
    }
    let before = SplitBefore {
        source_state: source.state.clone(),
        threads: snaps,
        moved: moved.iter().copied().collect(),
        events: planned.iter().flat_map(|p| p.range.iter().cloned()).collect(),
        read_seqs,
        created_topics: made.iter().map(|m| m.topic_id).collect(),
        created_threads: made.iter().flat_map(|m| m.created_threads.iter().copied()).collect(),
        range_threads: made.iter().filter_map(|m| m.range_thread).collect(),
    };
    let summary = if planned.len() == 1 { format!("created the topic {list}{tail}") } else { format!("created the topics {list}{tail}") };
    let mut touched = vec![source.id];
    touched.extend(made.iter().map(|m| m.topic_id));
    let id = record_external(state, Some(source.id), "split", Some(list.as_str()), &before, &summary, touched, actor, proposal_id).await?;
    state.bus.send(crate::services::stream::StreamMsg::Topics);
    let topics = made.iter().zip(&planned).map(|(m, p)| SplitTopic { topic_id: m.topic_id, name: p.name.clone(), thread_id: m.open_thread }).collect();
    Ok(SplitOut { id: Some(id), dry_run, summary, plan, topics })
}

pub async fn undo(state: &AppState, row: &AppliedRow, dry_run: bool, changes: &mut Vec<String>) -> ServiceResult<()> {
    let before: SplitBefore = serde_json::from_str(&row.before_json).map_err(|e| ServiceError::Internal(format!("applied record unreadable: {e}")))?;
    let source_id = row.topic_id.ok_or_else(|| ServiceError::Internal("split record has no topic".into()))?;
    let source = tq::get_topic(&state.pool, source_id).await?.ok_or(ServiceError::NotFound)?;
    let known: HashSet<i64> = before.events.iter().map(|e| e.id).collect();
    for t in &before.range_threads {
        if sq::event_snaps(&state.pool, &[*t]).await?.iter().any(|e| !known.contains(&e.id)) {
            return Err(ServiceError::Conflict("a split-off thread has new messages since the split; undo refused".into()));
        }
    }
    for (t, _) in &before.read_seqs {
        let back: Vec<EventSnap> = before.events.iter().filter(|e| e.thread_id == *t).cloned().collect();
        if sq::seqs_taken(&state.pool, *t, &back).await? {
            return Err(ServiceError::Conflict("the thread the messages came from has new messages since the split; undo refused".into()));
        }
    }
    let mut names = Vec::new();
    let mut folders = Vec::new();
    for id in &before.created_topics {
        let t = tq::get_topic(&state.pool, *id).await?.ok_or(ServiceError::NotFound)?;
        folders.push(t.folder.clone());
        let allowed: HashSet<i64> = before.moved.iter().chain(&before.created_threads).copied().collect();
        if tq::threads_of_topic(&state.pool, t.id).await?.iter().any(|x| !allowed.contains(&x.id)) {
            return Err(ServiceError::Conflict(format!("{} got another thread since the split; undo refused", t.name)));
        }
        names.push(t.name);
    }
    let all: Vec<i64> = before.moved.iter().chain(&before.created_threads).chain(before.read_seqs.iter().map(|(t, _)| t)).copied().collect();
    if all.iter().any(|t| busy(state, *t)) {
        return Err(ServiceError::Conflict("a thread of the split is working; try again when it is idle".into()));
    }
    if !before.moved.is_empty() {
        changes.push(format!("move {} back to {}", plural(before.moved.len(), "thread"), source.name));
    }
    if !before.events.is_empty() {
        changes.push(format!("put {} back where they were", plural(before.events.len(), "message")));
    }
    changes.push(format!("archive {}", names.join(", ")));
    if source.state != before.source_state {
        changes.push(format!("set {} back to {}", source.name, before.source_state));
    }
    if dry_run {
        return Ok(());
    }
    for t in &all {
        workers::retire_thread(state, *t).await;
    }
    let u = SplitUndo {
        source: source.id,
        source_state: &before.source_state,
        moved: &before.moved,
        threads: &before.threads,
        events: &before.events,
        read_seqs: &before.read_seqs,
        created_threads: &before.created_threads,
        created_topics: &before.created_topics,
    };
    sq::split_undo(&state.pool, &u, now_ms()).await?;
    for folder in &folders {
        for t in &before.moved {
            carry_handoff(Path::new(folder), Path::new(&source.folder), *t);
        }
    }
    if source.state != before.source_state && let Some(first) = before.created_topics.first() {
        slots::hand_over(state, *first, source.id).await?;
    }
    for id in &before.created_topics {
        slots::release(state, *id).await?;
    }
    Ok(())
}
