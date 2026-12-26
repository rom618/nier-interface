use super::worker_of;
use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::task_graph::{self, Change, NewTask, Target};
use crate::services::tasks::progress_of;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::{Json, routing::get, routing::post, Router};
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new().route("/internal/task/add", post(add)).route("/internal/task/set", post(set)).route("/internal/tasks", get(list))
}

const AFTER_HELP: &str = "after is required: the ids this task comes after, [] when nothing blocks it";

fn bad(message: &str) -> ServiceError {
    ServiceError::BadRequest(message.into())
}

fn id_of(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok()))
}

fn ids_of(v: &Value) -> ServiceResult<Vec<i64>> {
    let list = v.as_array().ok_or_else(|| bad("after must be a list of ids"))?;
    list.iter().map(|v| id_of(v).ok_or_else(|| bad("after must be a list of ids"))).collect()
}

/// Null and an absent field both read as absent.
fn given<'a>(body: &'a Value, key: &str) -> Option<&'a Value> {
    body.get(key).filter(|v| !v.is_null())
}

fn word<'a>(body: &'a Value, key: &str) -> ServiceResult<Option<&'a str>> {
    given(body, key).map(|v| v.as_str().ok_or_else(|| ServiceError::BadRequest(format!("{key} must be a string")))).transpose()
}

fn state_of(body: &Value) -> ServiceResult<Option<Target>> {
    word(body, "state")?.map(|w| Target::parse(w).ok_or_else(|| bad("state must be todo, run, done or dropped"))).transpose()
}

fn progress_in(body: &Value) -> ServiceResult<Option<Option<u8>>> {
    given(body, "progress").map(|v| progress_of(v).map(Some).ok_or_else(|| bad("progress must be 0 to 5"))).transpose()
}

fn new_task(body: &Value) -> ServiceResult<NewTask> {
    let state = state_of(body)?;
    if matches!(state, Some(Target::Done | Target::Dropped)) {
        return Err(bad("a new task is todo or run"));
    }
    Ok(NewTask {
        text: word(body, "text")?.ok_or_else(|| bad("text is required"))?.to_string(),
        after: ids_of(given(body, "after").ok_or_else(|| bad(AFTER_HELP))?)?,
        not_before: word(body, "from")?.map(str::to_string),
        run: state == Some(Target::Run),
        progress: progress_in(body)?.flatten(),
        note: word(body, "note")?.map(str::to_string),
        ..Default::default()
    })
}

/// `from: null` clears the date; every other absent or null field keeps its value.
fn change_of(body: &Value) -> ServiceResult<Change> {
    let not_before = match body.get("from") {
        Some(Value::Null) => Some(None),
        _ => word(body, "from")?.map(|d| Some(d.to_string())),
    };
    Ok(Change {
        state: state_of(body)?,
        text: word(body, "text")?.map(str::to_string),
        after: given(body, "after").map(ids_of).transpose()?,
        not_before,
        progress: progress_in(body)?,
        note: word(body, "note")?.map(|n| Some(n.to_string())),
    })
}

async fn add(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    Ok(Json(json!({"text": task_graph::add_for_thread(&state, worker.thread_id, new_task(&body)?).await?})))
}

async fn set(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<Value>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let id = given(&body, "id").and_then(id_of).ok_or_else(|| bad("id is required: task_list gives the ids"))?;
    Ok(Json(json!({"text": task_graph::set_for_thread(&state, worker.thread_id, id, change_of(&body)?).await?})))
}

async fn list(State(state): State<AppState>, headers: HeaderMap) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    Ok(Json(json!({"text": task_graph::list_for_thread(&state, worker.thread_id).await?})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_task_must_say_what_it_comes_after() {
        assert!(new_task(&json!({"text": "a"})).unwrap_err().to_string().contains("after is required"));
        let t = new_task(&json!({"text": "a", "after": [3, "#4"], "state": "run", "from": "2027-01-05"})).unwrap();
        assert_eq!((t.after, t.run, t.not_before.as_deref()), (vec![3, 4], true, Some("2027-01-05")));
        assert!(new_task(&json!({"text": "a", "after": [], "state": "done"})).is_err());
        assert!(new_task(&json!({"text": "a", "after": ["x"]})).is_err());
    }

    #[test]
    fn a_null_date_clears_and_an_absent_field_keeps() {
        let c = change_of(&json!({"from": null, "note": null, "after": null})).unwrap();
        assert_eq!((c.not_before, c.note, c.after, c.state), (Some(None), None, None, None));
        assert_eq!(change_of(&json!({})).unwrap().not_before, None);
    }
}
