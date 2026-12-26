//! The older ways to keep the list (native task tools, update_steps, the task verbs), written as tasks. None of them is refused for a missing order.

use crate::AppState;
use crate::db::events as events_q;
use crate::db::items::{self as iq, ItemRow};
use crate::db::{tasks as store, topics as topics_q, workers as workers_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::model::task::TaskState;
use crate::services::task_graph::{self, Change, MAX_TEXT, NewTask, Target};
use crate::services::tasks::{self, Status, StepAction, TaskStep, drift, plan_step, progress_of, steps_of, steps_with_ids};
use serde_json::{Value, json};

struct Conversation {
    thread_id: i64,
    topic_id: i64,
    session: String,
    event_id: Option<i64>,
}

fn target_of(status: Status) -> Target {
    match status {
        Status::Todo => Target::Todo,
        Status::Run => Target::Run,
        Status::Done => Target::Done,
        Status::Removed => Target::Dropped,
    }
}

fn clipped(text: &str) -> Option<String> {
    let text: String = text.trim().chars().take(MAX_TEXT).collect();
    (!text.is_empty()).then_some(text)
}

async fn task_in_topic(state: &AppState, topic_id: i64, id: i64) -> ServiceResult<Option<ItemRow>> {
    Ok(iq::get(&state.pool, id).await?.filter(|r| r.is_task() && r.topic_id == Some(topic_id) && r.state != "dismissed"))
}

/// The task an engine names by its own number in this conversation.
async fn numbered(state: &AppState, c: &Conversation, num: i64) -> ServiceResult<Option<ItemRow>> {
    match store::item_of_number(&state.pool, c.thread_id, num).await? {
        Some(id) => Ok(iq::get(&state.pool, id).await?),
        None => Ok(None),
    }
}

async fn linked(state: &AppState, c: &Conversation, local_id: &str) -> ServiceResult<Option<ItemRow>> {
    match store::linked(&state.pool, c.thread_id, &c.session, local_id).await? {
        Some(num) => numbered(state, c, num).await,
        None => Ok(None),
    }
}

async fn bind(state: &AppState, c: &Conversation, local_id: &str, item_id: i64) -> ServiceResult<()> {
    let num = store::number_of(&state.pool, c.thread_id, item_id).await?;
    store::link(&state.pool, c.thread_id, &c.session, local_id, num).await?;
    Ok(())
}

async fn create(state: &AppState, c: &Conversation, text: &str, wanted: Status, progress: Option<u8>, note: Option<String>) -> ServiceResult<Option<ItemRow>> {
    let Some(text) = clipped(text) else { return Ok(None) };
    let new = NewTask { topic_id: c.topic_id, thread_id: Some(c.thread_id), text, run: wanted == Status::Run, progress, note, event_id: c.event_id, ..Default::default() };
    let mut row = task_graph::add(state, new).await?;
    if matches!(wanted, Status::Done | Status::Removed) {
        row = task_graph::change(state, &row, Change { state: Some(target_of(wanted)), ..Default::default() }, false).await?;
    }
    store::number_of(&state.pool, c.thread_id, row.id).await?;
    Ok(Some(row))
}

async fn lenient(state: &AppState, row: &ItemRow, change: Change) -> ServiceResult<()> {
    task_graph::change(state, row, change, false).await?;
    Ok(())
}

async fn link_after(state: &AppState, row: ItemRow, before: i64) -> ServiceResult<()> {
    let mut after = row.after();
    if after.contains(&before) {
        return Ok(());
    }
    after.push(before);
    if let Err(e) = lenient(state, &row, Change { after: Some(after), ..Default::default() }).await {
        tracing::warn!(error = %e, item_id = row.id, "a link named by a task tool was not added");
    }
    Ok(())
}

async fn apply_links(state: &AppState, c: &Conversation, local_id: &str, blocked_by: &[String], blocks: &[String]) -> ServiceResult<()> {
    for other in blocked_by {
        if let (Some(row), Some(before)) = (linked(state, c, local_id).await?, linked(state, c, other).await?) {
            link_after(state, row, before.id).await?;
        }
    }
    for other in blocks {
        if let (Some(before), Some(row)) = (linked(state, c, local_id).await?, linked(state, c, other).await?) {
            link_after(state, row, before.id).await?;
        }
    }
    Ok(())
}

async fn created(state: &AppState, c: &Conversation, local_id: &str, text: String, progress: Option<u8>, note: Option<String>, nier_task: Option<i64>) -> ServiceResult<()> {
    if let Some(n) = nier_task {
        let known = match numbered(state, c, n).await? {
            Some(row) => Some(row),
            None => task_in_topic(state, c.topic_id, n).await?,
        };
        if let Some(row) = known.filter(|r| r.state != "dismissed") {
            return bind(state, c, local_id, row.id).await;
        }
    }
    if let Some(row) = linked(state, c, local_id).await? {
        return lenient(state, &row, Change { state: Some(Target::Todo), text: clipped(&text), progress: Some(progress), note: Some(note), ..Default::default() }).await;
    }
    if let Some(row) = create(state, c, &text, Status::Todo, progress, note).await? {
        bind(state, c, local_id, row.id).await?;
    }
    Ok(())
}

async fn todos(state: &AppState, c: &Conversation, list: Vec<(String, TaskState)>) -> ServiceResult<()> {
    for (text, task_state) in list {
        let wanted = Status::from(task_state);
        let open = store::of_thread(&state.pool, c.thread_id).await?.into_iter().find(|r| r.state != "closed" && clipped(&text).is_some_and(|t| t == r.text));
        match open {
            Some(row) => {
                let now = if row.task_state.as_deref() == Some("run") { Status::Run } else { Status::Todo };
                if now != wanted {
                    lenient(state, &row, Change { state: Some(target_of(wanted)), ..Default::default() }).await?;
                }
            }
            None => {
                create(state, c, &text, wanted, None, None).await?;
            }
        }
    }
    Ok(())
}

fn status_of_row(row: &ItemRow) -> Status {
    match (row.state.as_str(), row.task_state.as_deref()) {
        ("closed", _) => Status::Done,
        ("dismissed", _) => Status::Removed,
        (_, Some("run")) => Status::Run,
        _ => Status::Todo,
    }
}

/// Which earlier task each entry of a new list is: the same title first, then the same place when the length did not change.
fn matched(entries: &[(String, TaskState)], prev: &[(i64, i64)], rows: &[ItemRow]) -> Vec<Option<i64>> {
    let row = |id: i64| rows.iter().find(|r| r.id == id);
    let mut claimed: Vec<i64> = Vec::new();
    let mut out: Vec<Option<i64>> = vec![None; entries.len()];
    for (i, (title, _)) in entries.iter().enumerate() {
        let title = clipped(title).unwrap_or_default();
        let same = prev.iter().map(|(_, id)| *id).find(|id| !claimed.contains(id) && row(*id).is_some_and(|r| r.text == title));
        let found = same.or_else(|| rows.iter().find(|r| !claimed.contains(&r.id) && r.text == title && matches!(status_of_row(r), Status::Todo | Status::Run)).map(|r| r.id));
        if let Some(id) = found {
            claimed.push(id);
            out[i] = Some(id);
        }
    }
    if entries.len() == prev.len() {
        for (i, slot) in out.iter_mut().enumerate() {
            if slot.is_none()
                && let Some((_, id)) = prev.iter().find(|(idx, id)| usize::try_from(*idx) == Ok(i) && !claimed.contains(id) && row(*id).is_some_and(|r| r.state != "closed"))
            {
                claimed.push(*id);
                *slot = Some(*id);
            }
        }
    }
    out
}

async fn steps(state: &AppState, c: &Conversation, entries: &[(String, TaskState)]) -> ServiceResult<()> {
    let prev = store::step_items(&state.pool, c.thread_id, &c.session).await?;
    let mut rows = store::of_thread(&state.pool, c.thread_id).await?;
    let elsewhere: Vec<i64> = prev.iter().map(|(_, id)| *id).filter(|id| !rows.iter().any(|r| r.id == *id)).collect();
    rows.extend(crate::db::item_links::rows(&state.pool, &elsewhere).await?);
    let mut ids = Vec::with_capacity(entries.len());
    for ((title, task_state), slot) in entries.iter().zip(matched(entries, &prev, &rows)) {
        let wanted = Status::from(*task_state);
        match slot.and_then(|id| rows.iter().find(|r| r.id == id)) {
            Some(old) => {
                let new_state = (status_of_row(old) != wanted).then(|| target_of(wanted));
                let text = clipped(title).filter(|t| *t != old.text);
                if new_state.is_some() || text.is_some() {
                    lenient(state, old, Change { state: new_state, text, ..Default::default() }).await?;
                }
                ids.push(old.id);
            }
            None => ids.extend(create(state, c, title, wanted, None, None).await?.map(|r| r.id)),
        }
    }
    for (_, id) in &prev {
        if !ids.contains(id) && let Some(row) = rows.iter().find(|r| r.id == *id && matches!(status_of_row(r), Status::Todo | Status::Run)) {
            lenient(state, row, Change { state: Some(Target::Dropped), ..Default::default() }).await?;
        }
    }
    let before: Vec<i64> = prev.iter().map(|(_, id)| *id).collect();
    let in_place = prev.iter().enumerate().all(|(i, (idx, _))| usize::try_from(*idx) == Ok(i));
    if ids != before || !in_place {
        let mut nums = Vec::with_capacity(ids.len());
        for id in &ids {
            nums.push(store::number_of(&state.pool, c.thread_id, *id).await?);
        }
        store::set_step_links(&state.pool, c.thread_id, &c.session, &nums).await?;
    }
    Ok(())
}

async fn apply_step(state: &AppState, c: &Conversation, step: &TaskStep) -> ServiceResult<()> {
    let Some(action) = plan_step(step) else { return Ok(()) };
    match action {
        StepAction::Create { local_id, text, progress, note, nier_task } => created(state, c, &local_id, text, progress, note, nier_task).await?,
        StepAction::Update { local_id, status, text, progress, note, blocked_by, blocks } => {
            let Some(row) = linked(state, c, &local_id).await? else {
                tracing::warn!(thread_id = c.thread_id, local_id, "task update for a task Nier does not know");
                return Ok(());
            };
            if status.is_some() || text.is_some() || progress.is_some() || note.is_some() {
                let change = Change { state: status.map(target_of), text: text.as_deref().and_then(clipped), progress, note, ..Default::default() };
                lenient(state, &row, change).await?;
            }
            apply_links(state, c, &local_id, &blocked_by, &blocks).await?;
        }
        StepAction::Todos(list) => todos(state, c, list).await?,
        StepAction::Steps(entries) => steps(state, c, &entries).await?,
    }
    Ok(())
}

async fn conversation(state: &AppState, thread_id: i64, session_id: Option<String>, tool_use_id: &str) -> ServiceResult<Conversation> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let session = match session_id {
        Some(s) => s,
        None => workers_q::last_with_session(&state.pool, thread_id).await?.and_then(|w| w.session_id).unwrap_or_default(),
    };
    let (call, _) = events_q::tool_pair(&state.pool, thread_id, tool_use_id).await?;
    Ok(Conversation { thread_id, topic_id: thread.topic_id, session, event_id: call.map(|c| c.id) })
}

async fn ingest(state: &AppState, thread_id: i64, session_id: Option<String>, tool_use_id: &str) -> ServiceResult<()> {
    if !store::mark_step(&state.pool, tool_use_id, thread_id, crate::db::now_ms()).await? {
        return Ok(());
    }
    let (call, result) = events_q::tool_pair(&state.pool, thread_id, tool_use_id).await?;
    let rows: Vec<events_q::EventRow> = call.into_iter().chain(result).collect();
    let steps = steps_of(&rows);
    if let Some((key, message)) = drift(&steps) {
        crate::services::bugs::report(state, crate::services::bugs::BugKind::EngineWordingDrift, Some(key), &message).await;
    }
    let c = conversation(state, thread_id, session_id, tool_use_id).await?;
    for step in &steps {
        apply_step(state, &c, step).await?;
    }
    Ok(())
}

pub async fn on_result(state: &AppState, thread_id: i64, session_id: Option<String>, tool_use_id: &str) {
    if let Err(e) = ingest(state, thread_id, session_id, tool_use_id).await {
        tracing::warn!(error = %e, thread_id, "task step not applied");
    }
    tasks::publish(state, thread_id).await;
}

fn status_word(v: &Value) -> ServiceResult<Target> {
    v.as_str().and_then(Target::parse).ok_or_else(|| ServiceError::BadRequest("data.status must be todo, run, done or removed".into()))
}

fn change_of(text: Option<&str>, data: Option<&Value>) -> ServiceResult<Change> {
    let mut change = Change { text: text.map(str::to_string), ..Default::default() };
    let Some(d) = data else { return Ok(change) };
    if let Some(v) = d.get("status").filter(|v| !v.is_null()) {
        change.state = Some(status_word(v)?);
    }
    if let Some(v) = d.get("progress") {
        change.progress = Some(if v.is_null() { None } else { Some(progress_of(v).ok_or_else(|| ServiceError::BadRequest("data.progress must be 0 to 5".into()))?) });
    }
    if let Some(v) = d.get("note") {
        change.note = Some(v.as_str().map(str::to_string));
    }
    Ok(change)
}

async fn verb_add(state: &AppState, c: &Conversation, text: &str, data: Option<&Value>) -> ServiceResult<i64> {
    let wanted = change_of(None, data)?;
    let new = NewTask {
        topic_id: c.topic_id,
        thread_id: Some(c.thread_id),
        text: text.to_string(),
        run: wanted.state == Some(Target::Run),
        progress: wanted.progress.flatten(),
        note: wanted.note.flatten(),
        event_id: c.event_id,
        ..Default::default()
    };
    let row = task_graph::add(state, new).await?;
    if let Some(target @ (Target::Done | Target::Dropped)) = wanted.state {
        task_graph::change(state, &row, Change { state: Some(target), ..Default::default() }, false).await?;
    }
    Ok(row.id)
}

/// `data.id` is the item id; a session started before tasks were items gives its old number.
async fn verb_update(state: &AppState, c: &Conversation, data: Option<&Value>) -> ServiceResult<i64> {
    let num = crate::services::model::verb::id_of(data).ok_or_else(|| ServiceError::BadRequest("data.id must be a task number".into()))?;
    let direct = task_in_topic(state, c.topic_id, num).await?;
    let row = match direct {
        Some(row) if row.state == "open" => Some(row),
        direct => numbered(state, c, num).await?.filter(|r| r.state != "dismissed").or(direct),
    };
    let row = row.ok_or_else(|| ServiceError::BadRequest(format!("no task #{num} in this topic")))?;
    let new_text = data.and_then(|d| d.get("text")).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
    task_graph::change(state, &row, change_of(new_text, data)?, false).await?;
    Ok(row.id)
}

pub async fn press_verb(state: &AppState, thread_id: i64, verb: &str, text: &str, data: Option<&Value>) -> ServiceResult<Option<Value>> {
    if !matches!(verb, "task-add" | "task-update") {
        return Ok(None);
    }
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let event_id = store::last_event(&state.pool, thread_id).await?;
    let c = Conversation { thread_id, topic_id: thread.topic_id, session: String::new(), event_id };
    let id = if verb == "task-add" { verb_add(state, &c, text, data).await? } else { verb_update(state, &c, data).await? };
    Ok(Some(json!({"shown": true, "task_id": id})))
}

async fn backfill_thread(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let pool = &state.pool;
    let now = crate::db::now_ms();
    let Some(thread) = topics_q::get_thread(pool, thread_id).await? else { return Ok(()) };
    if !(state.engine.has(&thread.engine, "tasks") || state.engine.has(&thread.engine, "steps")) {
        return Ok(());
    }
    store::mark_step(pool, &format!("backfill2:{thread_id}"), thread_id, now).await?;
    let Some(since) = workers_q::session_start(pool, thread_id).await? else { return Ok(()) };
    let rows = events_q::tool_events_since(pool, thread_id, since).await?;
    for (id, step) in steps_with_ids(&rows) {
        if store::mark_step(pool, &id, thread_id, now).await? {
            let c = conversation(state, thread_id, None, &id).await?;
            apply_step(state, &c, &step).await?;
        }
    }
    Ok(())
}

pub async fn backfill(state: &AppState) -> ServiceResult<()> {
    for thread_id in store::threads_without_marker(&state.pool, "backfill2:%").await? {
        if let Err(e) = backfill_thread(state, thread_id).await {
            tracing::warn!(error = %e, thread_id, "task backfill failed");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_status_word_of_either_engine_style_maps_to_a_target() {
        for (word, want) in [("todo", Target::Todo), ("pending", Target::Todo), ("run", Target::Run), ("in_progress", Target::Run), ("done", Target::Done), ("completed", Target::Done), ("removed", Target::Dropped), ("deleted", Target::Dropped)] {
            assert_eq!(status_word(&json!(word)).unwrap(), want);
        }
        assert!(status_word(&json!("later")).is_err());
    }

    #[test]
    fn a_change_reads_status_progress_note_and_clears_with_null() {
        let c = change_of(Some("new"), Some(&json!({"status": "completed", "progress": "60%", "note": "where it stands"}))).unwrap();
        assert_eq!((c.state, c.text.as_deref(), c.progress, c.note), (Some(Target::Done), Some("new"), Some(Some(3)), Some(Some("where it stands".to_string()))));
        let c = change_of(None, Some(&json!({"progress": null, "note": null}))).unwrap();
        assert_eq!((c.progress, c.note), (Some(None), Some(None)));
        assert!(change_of(None, Some(&json!({"progress": "x"}))).is_err());
    }

    fn row(id: i64, text: &str, state: &str) -> ItemRow {
        ItemRow { id, text: text.into(), state: state.into(), ..Default::default() }
    }

    #[test]
    fn a_new_list_keeps_tasks_by_title_then_by_place() {
        let entries = [("b".to_string(), TaskState::Todo), ("a reworded".to_string(), TaskState::Run)];
        let rows = [row(1, "a", "open"), row(2, "b", "open")];
        assert_eq!(matched(&entries, &[(0, 2), (1, 1)], &rows), [Some(2), Some(1)]);
        assert_eq!(matched(&entries, &[(0, 1)], &rows), [Some(2), None]);
    }
}
