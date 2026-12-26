use crate::AppState;
use crate::db::events as events_q;
use crate::db::items::ItemRow;
use crate::db::tasks as task_store;
use crate::db::topics as topics_q;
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
    Update { local_id: String, status: Option<Status>, text: Option<String>, progress: Option<Option<u8>>, note: Option<Option<String>>, blocked_by: Vec<String>, blocks: Vec<String> },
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

fn ids_of(input: &Value, key: &str) -> Vec<String> {
    let ids = input.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    ids.iter().filter_map(|v| v.as_str().map(str::to_string).or_else(|| v.as_i64().map(|n| n.to_string()))).collect()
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
            Some(StepAction::Update { local_id: str_of(&step.input, "taskId")?.to_string(), status, text: str_of(&step.input, "subject").map(str::to_string), progress: progress_in(&step.input), note: note_of(&step.input), blocked_by: ids_of(&step.input, "addBlockedBy"), blocks: ids_of(&step.input, "addBlocks") })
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

fn line_of(row: ItemRow) -> TaskLine {
    let state = match (row.state.as_str(), row.task_state.as_deref()) {
        ("closed", _) => TaskState::Done,
        (_, Some("run")) => TaskState::Run,
        _ => TaskState::Todo,
    };
    TaskLine { id: row.id.to_string(), text: row.text, state, progress: row.progress.and_then(|p| u8::try_from(p).ok()), note: row.task_note }
}

pub async fn for_thread(state: &AppState, thread_id: i64) -> ServiceResult<Vec<TaskLine>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(task_store::of_thread(&state.pool, thread_id).await?.into_iter().map(line_of).collect())
}

pub async fn open_for_thread(state: &AppState, thread_id: i64) -> ServiceResult<Vec<TaskLine>> {
    Ok(task_store::of_thread(&state.pool, thread_id).await?.into_iter().map(line_of).filter(|t| t.state != TaskState::Done).collect())
}

pub async fn publish(state: &AppState, thread_id: i64) {
    match for_thread(state, thread_id).await {
        Ok(tasks) => state.bus.send(StreamMsg::Tasks { thread_id, tasks }),
        Err(e) => tracing::warn!(error = %e, thread_id, "task list not published"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    fn an_update_names_the_links_it_adds() {
        let step = TaskStep { name: "TaskUpdate".into(), input: json!({"taskId": "2", "addBlockedBy": ["1", 3], "addBlocks": ["4"]}), result: Some("Updated task #2 blockedBy".into()) };
        match plan_step(&step) {
            Some(StepAction::Update { blocked_by, blocks, .. }) => assert_eq!((blocked_by, blocks), (vec!["1".to_string(), "3".into()], vec!["4".into()])),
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
