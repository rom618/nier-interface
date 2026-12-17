use crate::AppState;
use crate::db::events as events_q;
use crate::db::tasks as task_store;
use crate::db::topics as topics_q;
use crate::db::workers as workers_q;
use crate::error::{ServiceError, ServiceResult};
use crate::services::stream::StreamMsg;
use serde_json::Value;
use std::collections::HashMap;

pub use crate::services::model::task::{TaskState, TaskLine};

pub const PROGRESS_STEPS: u8 = 5;
const NOTE_MAX: usize = 300;

fn steps_from(n: f64) -> Option<u8> {
    match n {
        n if !n.is_finite() || n < 0.0 => None,
        n if n <= f64::from(PROGRESS_STEPS) => Some(n.round() as u8),
        n if n <= 100.0 => Some((n / 20.0).round() as u8),
        _ => None,
    }
}

pub fn progress_of(v: &Value) -> Option<u8> {
    match v {
        Value::Number(n) => steps_from(n.as_f64()?),
        Value::String(s) => {
            let s = s.trim();
            if let Some(p) = s.strip_suffix('%') {
                let p: f64 = p.trim().parse().ok()?;
                return (0.0..=100.0).contains(&p).then(|| (p / 20.0).round() as u8);
            }
            if let Some((a, b)) = s.split_once('/') {
                let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                return (b > 0.0 && (0.0..=b).contains(&a)).then(|| (a / b * f64::from(PROGRESS_STEPS)).round() as u8);
            }
            steps_from(s.parse().ok()?)
        }
        _ => None,
    }
}

fn note_of(input: &Value) -> Option<Option<String>> {
    let d = input.get("description")?.as_str()?.trim();
    Some((!d.is_empty()).then(|| d.chars().take(NOTE_MAX).collect()))
}

fn progress_in(input: &Value) -> Option<Option<u8>> {
    input.get("metadata")?.get("progress").map(progress_of)
}

#[derive(Clone, Debug)]
pub struct TaskStep {
    pub name: String,
    pub input: Value,
    pub result: Option<String>,
}

pub fn is_task_tool(name: &str) -> bool {
    matches!(name, "TaskCreate" | "TaskUpdate" | "TodoWrite" | "update_steps")
}

fn state_of(status: &str) -> Option<TaskState> {
    match status {
        "pending" => Some(TaskState::Todo),
        "in_progress" => Some(TaskState::Run),
        "completed" => Some(TaskState::Done),
        _ => None,
    }
}

fn created_id(result: &str) -> Option<String> {
    let rest = result.strip_prefix("Task #")?;
    let id: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
    (!id.is_empty() && rest[id.len()..].starts_with(" created")).then_some(id)
}

fn str_of<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str)
}

fn step_status(word: &str) -> Option<TaskState> {
    match word {
        "pending" => Some(TaskState::Todo),
        "in_progress" => Some(TaskState::Run),
        "done" | "completed" => Some(TaskState::Done),
        _ => None,
    }
}

pub fn drift(steps: &[TaskStep]) -> Option<(&'static str, String)> {
    steps.iter().find_map(|s| match (&s.result, s.name.as_str()) {
        (Some(result), "TaskCreate") if created_id(result).is_none() => Some(("task-create", format!("a TaskCreate result does not read Task #<id> created: {}", result.chars().take(300).collect::<String>()))),
        (Some(_), "update_steps") if steps_entries(&s.input).is_some_and(|e| e.is_empty()) => Some(("update-steps", "an update_steps call carries no step with a title".to_string())),
        (Some(_), "update_steps") => s.input.get("steps").and_then(Value::as_array)?.iter().find_map(|e| {
            let word = str_of(e, "status")?;
            step_status(word).is_none().then(|| ("update-steps", format!("an update_steps status is not pending, in_progress or done: {}", word.chars().take(100).collect::<String>())))
        }),
        _ => None,
    })
}

pub fn steps_with_ids(rows: &[events_q::EventRow]) -> Vec<(String, TaskStep)> {
    let mut results: HashMap<String, String> = HashMap::new();
    for r in rows.iter().filter(|r| r.kind == "tool_result") {
        let body: Value = serde_json::from_str(&r.body_json).unwrap_or(Value::Null);
        if body.get("is_error").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let (Some(id), Some(content)) = (str_of(&body, "tool_use_id"), str_of(&body, "content")) {
            results.insert(id.to_string(), content.to_string());
        }
    }
    rows.iter()
        .filter(|r| r.kind == "tool_call")
        .filter_map(|r| {
            let body: Value = serde_json::from_str(&r.body_json).ok()?;
            let name = str_of(&body, "name")?;
            if !is_task_tool(name) {
                return None;
            }
            let id = str_of(&body, "id")?;
            Some((id.to_string(), TaskStep { name: name.to_string(), input: body.get("input").cloned().unwrap_or(Value::Null), result: results.get(id).cloned() }))
        })
        .collect()
}

pub fn steps_of(rows: &[events_q::EventRow]) -> Vec<TaskStep> {
    steps_with_ids(rows).into_iter().map(|(_, s)| s).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Todo,
    Run,
    Done,
    Removed,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Todo => "todo",
            Status::Run => "run",
            Status::Done => "done",
            Status::Removed => "removed",
        }
    }
}

impl From<TaskState> for Status {
    fn from(s: TaskState) -> Self {
        match s {
            TaskState::Todo => Status::Todo,
            TaskState::Run => Status::Run,
            TaskState::Done => Status::Done,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepAction {
    Create { local_id: String, text: String, progress: Option<u8>, note: Option<String>, nier_task: Option<i64> },
    Update { local_id: String, status: Option<Status>, text: Option<String>, progress: Option<Option<u8>>, note: Option<Option<String>> },
    Todos(Vec<(String, TaskState)>),
    Steps(Vec<(String, TaskState)>),
}

fn nier_task_of(input: &Value) -> Option<i64> {
    match input.get("metadata")?.get("nier_task")? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn plan_step(step: &TaskStep) -> Option<StepAction> {
    let result = step.result.as_ref()?;
    match step.name.as_str() {
        "TaskCreate" => Some(StepAction::Create {
            local_id: created_id(result)?,
            text: str_of(&step.input, "subject")?.to_string(),
            progress: progress_in(&step.input).flatten(),
            note: note_of(&step.input).flatten(),
            nier_task: nier_task_of(&step.input),
        }),
        "TaskUpdate" => {
            let status = str_of(&step.input, "status").and_then(|s| if s == "deleted" { Some(Status::Removed) } else { state_of(s).map(Status::from) });
            Some(StepAction::Update { local_id: str_of(&step.input, "taskId")?.to_string(), status, text: str_of(&step.input, "subject").map(str::to_string), progress: progress_in(&step.input), note: note_of(&step.input) })
        }
        "TodoWrite" => {
            let todos = step.input.get("todos").and_then(Value::as_array)?;
            Some(StepAction::Todos(
                todos
                    .iter()
                    .filter_map(|t| {
                        let text = str_of(t, "content").or_else(|| str_of(t, "subject"))?;
                        Some((text.to_string(), str_of(t, "status").and_then(state_of).unwrap_or(TaskState::Todo)))
                    })
                    .collect(),
            ))
        }
        "update_steps" => {
            let entries = steps_entries(&step.input)?;
            (!entries.is_empty()).then_some(StepAction::Steps(entries))
        }
        _ => None,
    }
}

fn steps_entries(input: &Value) -> Option<Vec<(String, TaskState)>> {
    let steps = input.get("steps").and_then(Value::as_array)?;
    Some(
        steps
            .iter()
            .filter_map(|e| {
                let title = str_of(e, "title")?.trim();
                (!title.is_empty()).then(|| (title.to_string(), str_of(e, "status").and_then(step_status).unwrap_or(TaskState::Todo)))
            })
            .collect(),
    )
}

fn line_of(row: task_store::TaskRow) -> TaskLine {
    let state = match row.state.as_str() {
        "run" => TaskState::Run,
        "done" => TaskState::Done,
        _ => TaskState::Todo,
    };
    TaskLine { id: row.num.to_string(), text: row.text, state, progress: row.progress.and_then(|p| u8::try_from(p).ok()), note: row.note }
}

async fn apply_step(state: &AppState, thread_id: i64, session_id: &str, step: &TaskStep, tool_use_id: &str) -> ServiceResult<()> {
    let Some(action) = plan_step(step) else { return Ok(()) };
    let pool = &state.pool;
    let now = crate::db::now_ms();
    match action {
        StepAction::Create { local_id, text, progress, note, nier_task } => {
            if let Some(n) = nier_task
                && task_store::get(pool, thread_id, n).await?.is_some_and(|t| t.state != "removed")
            {
                task_store::link(pool, thread_id, session_id, &local_id, n).await?;
                return Ok(());
            }
            if let Some(n) = task_store::linked(pool, thread_id, session_id, &local_id).await? {
                let patch = task_store::TaskPatch { state: Some("todo".into()), text: Some(text), progress: Some(progress.map(i64::from)), note: Some(note), ..Default::default() };
                task_store::update(pool, thread_id, n, &patch, now).await?;
                return Ok(());
            }
            let n = task_store::insert(pool, thread_id, &text, "todo", progress.map(i64::from), note.as_deref(), Some(tool_use_id), now).await?;
            task_store::link(pool, thread_id, session_id, &local_id, n).await?;
        }
        StepAction::Update { local_id, status, text, progress, note } => {
            let Some(n) = task_store::linked(pool, thread_id, session_id, &local_id).await? else {
                tracing::warn!(thread_id, local_id, "task update for a task Nier does not know");
                return Ok(());
            };
            let patch = task_store::TaskPatch { state: status.map(|s| s.as_str().to_string()), text, progress: progress.map(|p| p.map(i64::from)), note };
            task_store::update(pool, thread_id, n, &patch, now).await?;
        }
        StepAction::Steps(entries) => apply_steps(state, thread_id, session_id, &entries, tool_use_id, now).await?,
        StepAction::Todos(items) => {
            for (text, task_state) in items {
                let wanted = Status::from(task_state).as_str().to_string();
                match task_store::find_open_by_text(pool, thread_id, &text, &[]).await? {
                    Some(t) => {
                        if t.state != wanted {
                            task_store::update(pool, thread_id, t.num, &task_store::TaskPatch { state: Some(wanted), ..Default::default() }, now).await?;
                        }
                    }
                    None => {
                        task_store::insert(pool, thread_id, &text, &wanted, None, None, Some(tool_use_id), now).await?;
                    }
                }
            }
        }
    }
    Ok(())
}

async fn apply_steps(state: &AppState, thread_id: i64, session_id: &str, entries: &[(String, TaskState)], tool_use_id: &str, now: i64) -> ServiceResult<()> {
    let mut tx = crate::db::begin_write(&state.pool).await?;
    let prev = task_store::step_links_in(&mut tx, thread_id, session_id).await?;
    let mut rows: HashMap<i64, task_store::TaskRow> = HashMap::new();
    for (_, num) in &prev {
        if let Some(row) = task_store::get_in(&mut tx, thread_id, *num).await? {
            rows.insert(*num, row);
        }
    }
    let mut claimed: Vec<i64> = Vec::new();
    let mut matched: Vec<Option<i64>> = vec![None; entries.len()];
    for (i, (title, _)) in entries.iter().enumerate() {
        let same = prev.iter().map(|(_, n)| *n).find(|n| !claimed.contains(n) && rows.get(n).is_some_and(|r| &r.text == title));
        let found = match same {
            Some(n) => Some(n),
            None => task_store::find_open_by_text_in(&mut tx, thread_id, title, &claimed).await?.map(|t| t.num),
        };
        if let Some(n) = found {
            claimed.push(n);
            matched[i] = Some(n);
        }
    }
    if entries.len() == prev.len() {
        for (i, slot) in matched.iter_mut().enumerate() {
            if slot.is_none()
                && let Some((_, n)) = prev.iter().find(|(idx, n)| usize::try_from(*idx) == Ok(i) && !claimed.contains(n) && rows.get(n).is_some_and(|r| r.state != "done"))
            {
                claimed.push(*n);
                *slot = Some(*n);
            }
        }
    }
    let mut nums = Vec::with_capacity(entries.len());
    for ((title, task_state), slot) in entries.iter().zip(matched) {
        let wanted = Status::from(*task_state).as_str();
        let num = match slot {
            Some(n) => {
                let old = match rows.get(&n) {
                    Some(r) => Some(r.clone()),
                    None => task_store::get_in(&mut tx, thread_id, n).await?,
                };
                if let Some(old) = old {
                    let patch = task_store::TaskPatch { state: (old.state != wanted).then(|| wanted.to_string()), text: (&old.text != title).then(|| title.clone()), ..Default::default() };
                    if patch.state.is_some() || patch.text.is_some() {
                        task_store::update_in(&mut tx, thread_id, n, &patch, now).await?;
                    }
                }
                n
            }
            None => task_store::insert_in(&mut tx, thread_id, title, wanted, None, None, Some(tool_use_id), now).await?,
        };
        nums.push(num);
    }
    for (_, n) in &prev {
        if !claimed.contains(n) && rows.get(n).is_some_and(|r| r.state == "todo" || r.state == "run") {
            task_store::update_in(&mut tx, thread_id, *n, &task_store::TaskPatch { state: Some("removed".into()), ..Default::default() }, now).await?;
        }
    }
    let links: Vec<(i64, i64)> = nums.iter().enumerate().map(|(i, n)| (i as i64, *n)).collect();
    if links != prev {
        task_store::clear_step_links_in(&mut tx, thread_id, session_id).await?;
        for (i, n) in &links {
            task_store::link_in(&mut tx, thread_id, session_id, &format!("step:{i}"), *n).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

async fn session_for(state: &AppState, thread_id: i64, given: Option<String>) -> ServiceResult<String> {
    if let Some(s) = given {
        return Ok(s);
    }
    Ok(workers_q::last_with_session(&state.pool, thread_id).await?.and_then(|w| w.session_id).unwrap_or_default())
}

async fn ingest(state: &AppState, thread_id: i64, session_id: Option<String>, tool_use_id: &str) -> ServiceResult<()> {
    if !task_store::mark_step(&state.pool, tool_use_id, thread_id, crate::db::now_ms()).await? {
        return Ok(());
    }
    let (call, result) = events_q::tool_pair(&state.pool, thread_id, tool_use_id).await?;
    let rows: Vec<events_q::EventRow> = call.into_iter().chain(result).collect();
    let steps = steps_of(&rows);
    if let Some((key, message)) = drift(&steps) {
        crate::services::bugs::report(state, crate::services::bugs::BugKind::EngineWordingDrift, Some(key), &message).await;
    }
    let session = session_for(state, thread_id, session_id).await?;
    for step in &steps {
        apply_step(state, thread_id, &session, step, tool_use_id).await?;
    }
    Ok(())
}

pub async fn on_result(state: &AppState, thread_id: i64, session_id: Option<String>, tool_use_id: &str) {
    if let Err(e) = ingest(state, thread_id, session_id, tool_use_id).await {
        tracing::warn!(error = %e, thread_id, "task step not applied");
    }
    publish(state, thread_id).await;
}

pub async fn for_thread(state: &AppState, thread_id: i64) -> ServiceResult<Vec<TaskLine>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(task_store::list(&state.pool, thread_id).await?.into_iter().map(line_of).collect())
}

pub async fn open_for_thread(state: &AppState, thread_id: i64) -> ServiceResult<Vec<TaskLine>> {
    Ok(task_store::list_open(&state.pool, thread_id).await?.into_iter().map(line_of).collect())
}

pub async fn publish(state: &AppState, thread_id: i64) {
    match for_thread(state, thread_id).await {
        Ok(tasks) => state.bus.send(StreamMsg::Tasks { thread_id, tasks }),
        Err(e) => tracing::warn!(error = %e, thread_id, "task list not published"),
    }
}

fn status_of(v: &Value) -> ServiceResult<&'static str> {
    match v.as_str().map(str::trim) {
        Some("todo" | "pending") => Ok("todo"),
        Some("run" | "in_progress") => Ok("run"),
        Some("done" | "completed") => Ok("done"),
        Some("removed" | "deleted") => Ok("removed"),
        _ => Err(ServiceError::BadRequest("data.status must be todo, run, done or removed".into())),
    }
}

fn patch_of(text: Option<&str>, data: Option<&Value>) -> ServiceResult<task_store::TaskPatch> {
    let mut patch = task_store::TaskPatch { text: text.map(str::to_string), ..Default::default() };
    let Some(d) = data else { return Ok(patch) };
    if let Some(v) = d.get("status").filter(|v| !v.is_null()) {
        patch.state = Some(status_of(v)?.to_string());
    }
    if let Some(v) = d.get("progress") {
        patch.progress = Some(if v.is_null() { None } else { Some(i64::from(progress_of(v).ok_or_else(|| ServiceError::BadRequest("data.progress must be 0 to 5".into()))?)) });
    }
    if let Some(v) = d.get("note") {
        patch.note = Some(v.as_str().map(|n| n.trim().chars().take(NOTE_MAX).collect::<String>()).filter(|n| !n.is_empty()));
    }
    Ok(patch)
}

pub async fn press_verb(state: &AppState, thread_id: i64, verb: &str, text: &str, data: Option<&Value>) -> ServiceResult<Option<Value>> {
    let now = crate::db::now_ms();
    let out = match verb {
        "task-add" => {
            let patch = patch_of(None, data)?;
            let status = patch.state.as_deref().unwrap_or("todo");
            let num = task_store::insert(&state.pool, thread_id, text.trim(), status, patch.progress.flatten(), patch.note.clone().flatten().as_deref(), None, now).await?;
            serde_json::json!({"shown": true, "task_id": num})
        }
        "task-update" => {
            let num = data.and_then(|d| d.get("id")).and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))).ok_or_else(|| ServiceError::BadRequest("data.id must be a task number".into()))?;
            if !task_store::get(&state.pool, thread_id, num).await?.is_some_and(|t| t.state != "removed") {
                return Err(ServiceError::BadRequest(format!("no task #{num} in this thread")));
            }
            let new_text = data.and_then(|d| d.get("text")).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
            task_store::update(&state.pool, thread_id, num, &patch_of(new_text, data)?, now).await?;
            serde_json::json!({"shown": true, "task_id": num})
        }
        _ => return Ok(None),
    };
    publish(state, thread_id).await;
    Ok(Some(out))
}

pub async fn on_rewind(state: &AppState, thread_id: i64) {
    match task_store::remove_rewound(&state.pool, thread_id, crate::db::now_ms()).await {
        Ok(_) => publish(state, thread_id).await,
        Err(e) => tracing::warn!(error = %e, thread_id, "rewound tasks not removed"),
    }
}

async fn backfill_thread(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let pool = &state.pool;
    let now = crate::db::now_ms();
    let Some(thread) = topics_q::get_thread(pool, thread_id).await? else { return Ok(()) };
    if !(state.engine.has(&thread.engine, "tasks") || state.engine.has(&thread.engine, "steps")) {
        return Ok(());
    }
    task_store::mark_step(pool, &format!("backfill2:{thread_id}"), thread_id, now).await?;
    let Some(since) = workers_q::session_start(pool, thread_id).await? else { return Ok(()) };
    let rows = events_q::tool_events_since(pool, thread_id, since).await?;
    let session = session_for(state, thread_id, None).await?;
    for (id, step) in steps_with_ids(&rows) {
        if task_store::mark_step(pool, &id, thread_id, now).await? {
            apply_step(state, thread_id, &session, &step, &id).await?;
        }
    }
    Ok(())
}

pub async fn backfill(state: &AppState) -> ServiceResult<()> {
    for thread_id in task_store::threads_without_marker(&state.pool, "backfill2:%").await? {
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
    fn a_status_word_of_either_engine_style_maps_to_a_state() {
        for (w, want) in [("todo", "todo"), ("pending", "todo"), ("run", "run"), ("in_progress", "run"), ("done", "done"), ("completed", "done"), ("removed", "removed"), ("deleted", "removed")] {
            assert_eq!(status_of(&json!(w)).unwrap(), want);
        }
        assert!(status_of(&json!("later")).is_err());
    }

    #[test]
    fn a_patch_reads_status_progress_note_and_clears_with_null() {
        let p = patch_of(Some("new"), Some(&json!({"status": "completed", "progress": "60%", "note": " where it stands "}))).unwrap();
        assert_eq!((p.state.as_deref(), p.text.as_deref(), p.progress, p.note), (Some("done"), Some("new"), Some(Some(3)), Some(Some("where it stands".to_string()))));
        let p = patch_of(None, Some(&json!({"progress": null, "note": ""}))).unwrap();
        assert_eq!((p.progress, p.note), (Some(None), Some(None)));
        assert!(patch_of(None, Some(&json!({"progress": "x"}))).is_err());
    }

    fn create(id: &str, subject: &str) -> TaskStep {
        TaskStep { name: "TaskCreate".into(), input: json!({"subject": subject}), result: Some(format!("Task #{id} created successfully: {subject}")) }
    }

    fn update(id: &str, status: &str) -> TaskStep {
        TaskStep { name: "TaskUpdate".into(), input: json!({"taskId": id, "status": status}), result: Some(format!("Updated task #{id} status")) }
    }

    #[test]
    fn a_create_plans_a_task_with_its_local_id() {
        assert_eq!(plan_step(&create("7", "a")), Some(StepAction::Create { local_id: "7".into(), text: "a".into(), progress: None, note: None, nier_task: None }));
    }

    #[test]
    fn an_update_plans_a_status_change() {
        match plan_step(&update("1", "in_progress")) {
            Some(StepAction::Update { local_id, status, .. }) => assert_eq!((local_id.as_str(), status), ("1", Some(Status::Run))),
            other => panic!("{other:?}"),
        }
        match plan_step(&update("1", "completed")) {
            Some(StepAction::Update { status, .. }) => assert_eq!(status, Some(Status::Done)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn deleted_becomes_removed() {
        match plan_step(&update("1", "deleted")) {
            Some(StepAction::Update { status, .. }) => assert_eq!(status, Some(Status::Removed)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_call_without_a_result_plans_nothing() {
        let mut step = create("1", "a");
        step.result = None;
        assert_eq!(plan_step(&step), None);
        let step = TaskStep { name: "TaskUpdate".into(), input: json!({"taskId": "1", "status": "completed"}), result: None };
        assert_eq!(plan_step(&step), None);
    }

    #[test]
    fn a_create_with_a_result_in_another_wording_plans_nothing() {
        let odd = TaskStep { name: "TaskCreate".into(), input: json!({"subject": "a"}), result: Some("Created task 1".into()) };
        assert_eq!(plan_step(&odd), None);
    }

    #[test]
    fn todo_write_plans_every_item() {
        let step = TaskStep { name: "TodoWrite".into(), input: json!({"todos": [{"content": "x", "status": "completed"}, {"content": "y", "status": "in_progress"}, {"subject": "z"}]}), result: Some("ok".into()) };
        assert_eq!(plan_step(&step), Some(StepAction::Todos(vec![("x".into(), TaskState::Done), ("y".into(), TaskState::Run), ("z".into(), TaskState::Todo)])));
    }

    #[test]
    fn nier_task_is_read_from_a_number_or_a_string() {
        for v in [json!(3), json!("3")] {
            let step = TaskStep { name: "TaskCreate".into(), input: json!({"subject": "a", "metadata": {"nier_task": v}}), result: Some("Task #1 created successfully: a".into()) };
            match plan_step(&step) {
                Some(StepAction::Create { nier_task, .. }) => assert_eq!(nier_task, Some(3)),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_create_result_in_another_wording_is_drift() {
        assert!(drift(&[create("1", "a"), update("1", "completed")]).is_none());
        let odd = TaskStep { name: "TaskCreate".into(), input: json!({"subject": "a"}), result: Some("Created task 1".into()) };
        assert!(drift(&[odd]).unwrap().1.contains("Created task 1"));
    }

    fn update_steps(entries: Value, result: Option<&str>) -> TaskStep {
        TaskStep { name: "update_steps".into(), input: json!({"steps": entries}), result: result.map(str::to_string) }
    }

    #[test]
    fn update_steps_plans_every_step_with_its_status() {
        let first = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/agy-update-steps.jsonl")).unwrap().lines().next().map(|l| serde_json::from_str::<Value>(l).unwrap()).unwrap();
        let step = TaskStep { name: "update_steps".into(), input: first["input"].clone(), result: Some(String::new()) };
        match plan_step(&step) {
            Some(StepAction::Steps(items)) => assert_eq!(items.iter().map(|(_, s)| *s).collect::<Vec<_>>(), [TaskState::Run, TaskState::Todo, TaskState::Todo, TaskState::Todo, TaskState::Todo, TaskState::Todo]),
            other => panic!("{other:?}"),
        }
        assert!(drift(&[step]).is_none());
    }

    #[test]
    fn an_unknown_step_status_is_todo_and_drift() {
        let step = update_steps(json!([{"title": " a ", "status": "blocked"}, {"title": " ", "status": "done"}]), Some(""));
        assert_eq!(plan_step(&step), Some(StepAction::Steps(vec![("a".into(), TaskState::Todo)])));
        let (key, message) = drift(&[step]).unwrap();
        assert_eq!(key, "update-steps");
        assert!(message.contains("blocked"));
    }

    #[test]
    fn an_update_steps_without_result_plans_nothing() {
        assert_eq!(plan_step(&update_steps(json!([{"title": "a", "status": "done"}]), None)), None);
    }

    #[test]
    fn an_empty_update_steps_plans_nothing_and_is_drift() {
        for entries in [json!([]), json!([{"title": " ", "status": "done"}])] {
            let step = update_steps(entries, Some(""));
            assert_eq!(plan_step(&step), None);
            assert!(drift(&[step]).is_some_and(|(key, _)| key == "update-steps"));
        }
    }

    #[test]
    fn progress_is_five_steps_from_steps_percents_or_fractions() {
        for (v, want) in [(json!(0), Some(0)), (json!(3), Some(3)), (json!(5), Some(5)), (json!(2.6), Some(3)), (json!(60), Some(3)), (json!(100), Some(5)), (json!("40%"), Some(2)), (json!(" 3/4 "), Some(4)), (json!("2"), Some(2)), (json!(-1), None), (json!(101), None), (json!("5/4"), None), (json!("x"), None), (json!(true), None), (json!(null), None)] {
            assert_eq!(progress_of(&v), want, "{v}");
        }
    }

    #[test]
    fn metadata_progress_and_description_follow_the_task() {
        let step = TaskStep { name: "TaskCreate".into(), input: json!({"subject": "fix", "description": "asked by the user", "metadata": {"progress": 0}}), result: Some("Task #1 created successfully: fix".into()) };
        match plan_step(&step) {
            Some(StepAction::Create { progress, note, .. }) => assert_eq!((progress, note.as_deref()), (Some(0), Some("asked by the user"))),
            other => panic!("{other:?}"),
        }
        let step = TaskStep { name: "TaskUpdate".into(), input: json!({"taskId": "1", "metadata": {"progress": null}}), result: Some("Updated task #1".into()) };
        match plan_step(&step) {
            Some(StepAction::Update { progress, note, status, .. }) => assert_eq!((progress, note, status), (Some(None), None, None)),
            other => panic!("{other:?}"),
        }
        let long = "x".repeat(500);
        let step = TaskStep { name: "TaskUpdate".into(), input: json!({"taskId": "1", "description": long}), result: Some("Updated task #1".into()) };
        match plan_step(&step) {
            Some(StepAction::Update { note: Some(Some(n)), .. }) => assert_eq!(n.chars().count(), 300),
            other => panic!("{other:?}"),
        }
    }
}
