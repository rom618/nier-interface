use crate::AppState;
use crate::db::pending::{self as q, PendingRow};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use crate::services::stream::StreamMsg;
use crate::services::workers;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::oneshot;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AnswerIn {
    pub allow: Option<bool>,
    pub choice: Option<String>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AnswerOut {
    pub answered: bool,
    pub delivered: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct PendingView {
    pub id: i64,
    pub thread_id: i64,
    pub kind: String,
    pub payload: Value,
    pub created: i64,
    pub needs_you: bool,
}

impl From<PendingRow> for PendingView {
    fn from(r: PendingRow) -> Self {
        PendingView { id: r.id, thread_id: r.thread_id, kind: r.kind, payload: serde_json::from_str(&r.payload_json).unwrap_or(Value::Null), created: r.created, needs_you: r.hook_lost }
    }
}

#[derive(Debug, Clone)]
pub struct Decision {
    pub allow: bool,
    pub message: Option<String>,
}

#[derive(Default)]
pub struct Waiters {
    map: Mutex<HashMap<i64, oneshot::Sender<Decision>>>,
}

impl Waiters {
    fn add(&self, id: i64) -> oneshot::Receiver<Decision> {
        let (tx, rx) = oneshot::channel();
        self.map.lock().unwrap().insert(id, tx);
        rx
    }

    fn take(&self, id: i64) -> Option<oneshot::Sender<Decision>> {
        self.map.lock().unwrap().remove(&id)
    }
}

pub async fn open(state: &AppState, thread_id: i64, worker_id: Option<i64>, kind: &str, payload: &Value) -> ServiceResult<i64> {
    let id = q::insert(&state.pool, thread_id, worker_id, kind, &payload.to_string(), now_ms()).await?;
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id, kind: kind.to_string(), open: true });
    Ok(id)
}

pub async fn list_open(state: &AppState) -> ServiceResult<Vec<PendingView>> {
    Ok(q::list_open(&state.pool).await?.into_iter().map(PendingView::from).collect())
}

struct HoldGuard {
    state: AppState,
    id: i64,
    thread_id: i64,
    armed: bool,
}

impl Drop for HoldGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (state, id, thread_id) = (self.state.clone(), self.id, self.thread_id);
        tokio::spawn(async move {
            state.pending_waiters.take(id);
            let _ = q::mark_hook_lost(&state.pool, id).await;
            bugs::report(&state, BugKind::PermissionHookLost, None, &format!("permission hook of pending {id} ended without an answer")).await;
            state.bus.send(StreamMsg::Pending { pending_id: id, thread_id, kind: "permission".into(), open: true });
        });
    }
}

pub async fn hold_permission(state: &AppState, worker_thread: i64, worker_id: i64, payload: Value) -> ServiceResult<Decision> {
    let id = open(state, worker_thread, Some(worker_id), "permission", &payload).await?;
    let rx = state.pending_waiters.add(id);
    let mut guard = HoldGuard { state: state.clone(), id, thread_id: worker_thread, armed: true };
    let decision = rx.await;
    guard.armed = false;
    decision.map_err(|_| ServiceError::Internal("pending was dropped".into()))
}

pub fn format_question_answer(payload: &Value, a: &AnswerIn) -> String {
    let question = payload.get("text").and_then(Value::as_str).unwrap_or("");
    let mut parts = Vec::new();
    if let Some(c) = &a.choice {
        parts.push(c.clone());
    }
    if let Some(t) = &a.text {
        parts.push(t.clone());
    }
    format!("Answer to your question \"{question}\": {}", parts.join(" / "))
}

pub async fn answer(state: &AppState, id: i64, a: AnswerIn, session: &str) -> ServiceResult<AnswerOut> {
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if row.answered.is_some() {
        return Err(ServiceError::Conflict("already answered".into()));
    }
    let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
    if row.kind == "permission" && a.allow.is_none() {
        return Err(ServiceError::BadRequest("allow is required for a permission".into()));
    }
    if row.kind == "question" && a.choice.is_none() && a.text.is_none() {
        return Err(ServiceError::BadRequest("choice or text is required for a question".into()));
    }
    let stored = serde_json::to_string(&a).map_err(|e| ServiceError::Internal(e.to_string()))?;
    if !q::answer(&state.pool, id, &stored, session, now_ms()).await? {
        return Err(ServiceError::Conflict("already answered".into()));
    }
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id: row.thread_id, kind: row.kind.clone(), open: false });
    let delivered = match row.kind.as_str() {
        "permission" => match state.pending_waiters.take(id) {
            Some(tx) => {
                let allow = a.allow.unwrap_or(false);
                let message = (!allow).then(|| a.text.clone().unwrap_or_else(|| "The user refused in the Nier interface.".into()));
                tx.send(Decision { allow, message }).is_ok()
            }
            None => false,
        },
        _ => {
            let text = format_question_answer(&payload, &a);
            workers::send_message(state, row.thread_id, &text).await.is_ok()
        }
    };
    let _ = topics_q::get_thread(&state.pool, row.thread_id).await?;
    Ok(AnswerOut { answered: true, delivered })
}

pub fn decision_json(d: &Decision) -> Value {
    match &d.message {
        Some(m) => json!({"allow": d.allow, "message": m}),
        None => json!({"allow": d.allow}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_answer_text() {
        let p = json!({"text": "Which db?"});
        let a = AnswerIn { allow: None, choice: Some("sqlite".into()), text: Some("because".into()) };
        assert_eq!(format_question_answer(&p, &a), "Answer to your question \"Which db?\": sqlite / because");
    }

    #[test]
    fn decision_shapes() {
        assert_eq!(decision_json(&Decision { allow: true, message: None }), json!({"allow": true}));
        assert_eq!(decision_json(&Decision { allow: false, message: Some("no".into()) }), json!({"allow": false, "message": "no"}));
    }
}
