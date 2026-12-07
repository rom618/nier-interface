use crate::AppState;
use crate::db::events as events_q;
use crate::db::topics as topics_q;
use crate::db::workers as workers_q;
use crate::error::{ServiceError, ServiceResult};
use crate::services::stream::StreamMsg;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Todo,
    Run,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct TaskLine {
    pub id: String,
    pub text: String,
    pub state: TaskState,
}

#[derive(Clone, Debug)]
pub struct TaskStep {
    pub name: String,
    pub input: Value,
    pub result: Option<String>,
}

pub fn is_task_tool(name: &str) -> bool {
    matches!(name, "TaskCreate" | "TaskUpdate" | "TodoWrite")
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

pub fn drift(steps: &[TaskStep]) -> Option<String> {
    steps.iter().find_map(|s| match (&s.result, s.name.as_str()) {
        (Some(result), "TaskCreate") if created_id(result).is_none() => Some(format!("a TaskCreate result does not read Task #<id> created: {}", result.chars().take(300).collect::<String>())),
        _ => None,
    })
}

pub fn derive(steps: &[TaskStep]) -> Vec<TaskLine> {
    let mut list: Vec<TaskLine> = Vec::new();
    for step in steps {
        let Some(result) = &step.result else { continue };
        match step.name.as_str() {
            "TaskCreate" => {
                if let (Some(id), Some(subject)) = (created_id(result), str_of(&step.input, "subject")) {
                    list.retain(|t| t.id != id);
                    list.push(TaskLine { id, text: subject.to_string(), state: TaskState::Todo });
                }
            }
            "TaskUpdate" => {
                let Some(id) = str_of(&step.input, "taskId") else { continue };
                let status = str_of(&step.input, "status");
                if status == Some("deleted") {
                    list.retain(|t| t.id != id);
                    continue;
                }
                if let Some(t) = list.iter_mut().find(|t| t.id == id) {
                    if let Some(s) = status.and_then(state_of) {
                        t.state = s;
                    }
                    if let Some(subject) = str_of(&step.input, "subject") {
                        t.text = subject.to_string();
                    }
                }
            }
            "TodoWrite" => {
                let todos = step.input.get("todos").and_then(Value::as_array).cloned().unwrap_or_default();
                list = todos
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| {
                        let text = str_of(t, "content").or_else(|| str_of(t, "subject"))?;
                        let state = str_of(t, "status").and_then(state_of).unwrap_or(TaskState::Todo);
                        Some(TaskLine { id: (i + 1).to_string(), text: text.to_string(), state })
                    })
                    .collect();
            }
            _ => {}
        }
    }
    list
}

pub fn steps_of(rows: &[events_q::EventRow]) -> Vec<TaskStep> {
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
            Some(TaskStep { name: name.to_string(), input: body.get("input").cloned().unwrap_or(Value::Null), result: results.get(id).cloned() })
        })
        .collect()
}

pub async fn for_thread(state: &AppState, thread_id: i64) -> ServiceResult<Vec<TaskLine>> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    if !state.engine.has(&topic.engine, "tasks") {
        return Ok(Vec::new());
    }
    let Some(since) = workers_q::latest_start(&state.pool, thread_id).await? else { return Ok(Vec::new()) };
    let rows = events_q::tool_events_since(&state.pool, thread_id, since).await?;
    Ok(derive(&steps_of(&rows)))
}

async fn report_drift(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let Some(since) = workers_q::latest_start(&state.pool, thread_id).await? else { return Ok(()) };
    let rows = events_q::tool_events_since(&state.pool, thread_id, since).await?;
    if let Some(message) = drift(&steps_of(&rows)) {
        crate::services::bugs::report(state, crate::services::bugs::BugKind::EngineWordingDrift, Some("task-create"), &message).await;
    }
    Ok(())
}

pub async fn publish(state: &AppState, thread_id: i64) {
    if let Err(e) = report_drift(state, thread_id).await {
        tracing::warn!(error = %e, thread_id, "task wording not checked");
    }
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
    fn task_create_then_update_shows_run_then_done() {
        let mut steps = vec![create("1", "a"), create("2", "b"), update("1", "in_progress")];
        let list = derive(&steps);
        assert_eq!(list.iter().map(|t| t.state).collect::<Vec<_>>(), [TaskState::Run, TaskState::Todo]);
        steps.push(update("1", "completed"));
        let list = derive(&steps);
        assert_eq!(list[0], TaskLine { id: "1".into(), text: "a".into(), state: TaskState::Done });
        assert_eq!(list[1].state, TaskState::Todo);
    }

    #[test]
    fn todo_write_replaces_the_list() {
        let steps = vec![
            create("1", "old"),
            TaskStep { name: "TodoWrite".into(), input: json!({"todos": [{"content": "x", "status": "completed"}, {"content": "y", "status": "in_progress"}, {"content": "z", "status": "pending"}]}), result: Some("ok".into()) },
        ];
        let list = derive(&steps);
        assert_eq!(list.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["x", "y", "z"]);
        assert_eq!(list.iter().map(|t| t.state).collect::<Vec<_>>(), [TaskState::Done, TaskState::Run, TaskState::Todo]);
    }

    #[test]
    fn deleted_task_disappears() {
        let steps = vec![create("1", "a"), create("2", "b"), update("1", "deleted")];
        let list = derive(&steps);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "2");
    }

    #[test]
    fn a_create_result_in_another_wording_is_drift() {
        assert!(drift(&[create("1", "a"), update("1", "completed")]).is_none());
        let odd = TaskStep { name: "TaskCreate".into(), input: json!({"subject": "a"}), result: Some("Created task 1".into()) };
        assert!(drift(&[odd]).unwrap().contains("Created task 1"));
    }

    #[test]
    fn a_call_without_a_result_changes_nothing() {
        let steps = vec![create("1", "a"), TaskStep { name: "TaskUpdate".into(), input: json!({"taskId": "1", "status": "completed"}), result: None }];
        assert_eq!(derive(&steps)[0].state, TaskState::Todo);
    }
}
