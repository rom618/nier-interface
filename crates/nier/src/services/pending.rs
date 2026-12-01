use crate::AppState;
use crate::db::pending::{self as q, PendingRow};
use crate::db::now_ms;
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
    pub summary: String,
    pub choices: Vec<Choice>,
    pub allow_other: bool,
    pub payload: Value,
    pub created: i64,
    pub needs_you: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

pub fn normalize_choices(data: Option<&Value>) -> Vec<Choice> {
    let Some(list) = data.and_then(|d| d.get("choices")).and_then(Value::as_array) else { return Vec::new() };
    list.iter()
        .filter_map(|c| match c {
            Value::String(s) => Some(Choice { id: s.clone(), label: s.clone() }),
            Value::Object(o) => {
                let label = o.get("label").and_then(Value::as_str)?.to_string();
                let id = o.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| label.clone());
                Some(Choice { id, label })
            }
            _ => None,
        })
        .collect()
}

pub fn permission_summary(payload: &Value) -> String {
    let tool = payload.get("tool_name").and_then(Value::as_str).unwrap_or("tool");
    let input = payload.get("tool_input").unwrap_or(&Value::Null);
    if let Some(d) = input.get("description").and_then(Value::as_str).filter(|d| !d.trim().is_empty()) {
        return d.trim().to_string();
    }
    let first = ["command", "file_path", "pattern", "url", "path"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .or_else(|| input.as_object().and_then(|o| o.values().find_map(Value::as_str)))
        .unwrap_or("");
    let short: String = first.chars().take(60).collect();
    let verb = if tool == "Bash" { "Run" } else { "Use" };
    format!("{verb} {tool}: {short}")
}

impl From<PendingRow> for PendingView {
    fn from(r: PendingRow) -> Self {
        let payload: Value = serde_json::from_str(&r.payload_json).unwrap_or(Value::Null);
        let summary = if r.kind == "permission" { permission_summary(&payload) } else { payload.get("text").and_then(Value::as_str).unwrap_or("").to_string() };
        let choices = normalize_choices(Some(&payload));
        let allow_other = payload.get("allow_other").and_then(Value::as_bool).unwrap_or(true);
        PendingView { id: r.id, thread_id: r.thread_id, kind: r.kind, summary, choices, allow_other, payload, created: r.created, needs_you: r.hook_lost }
    }
}

#[derive(Debug, Clone)]
pub struct Decision {
    pub updated_permissions: Vec<Value>,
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
    crate::services::items::mirror_pending(state, thread_id, id, kind, payload).await?;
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
    if let Some(decision) = redirect_tool(&payload) {
        return Ok(decision);
    }
    let id = q::insert(&state.pool, worker_thread, Some(worker_id), "permission", &payload.to_string(), now_ms()).await?;
    let rx = state.pending_waiters.add(id);
    let mut guard = HoldGuard { state: state.clone(), id, thread_id: worker_thread, armed: true };
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id: worker_thread, kind: "permission".into(), open: true });
    crate::services::items::mirror_pending(state, worker_thread, id, "permission", &payload).await?;
    let decision = rx.await;
    guard.armed = false;
    decision.map_err(|_| ServiceError::Internal("pending was dropped".into()))
}

const ASK_TOOLS: [&str; 1] = ["AskUserQuestion"];

pub fn redirect_tool(payload: &Value) -> Option<Decision> {
    let tool = payload.get("tool_name").and_then(Value::as_str)?;
    ASK_TOOLS.contains(&tool).then(|| Decision {
        allow: false,
        message: Some("Questions to the user go through the signal tool in Nier: press the `question` verb with the question as text, and put the options in that text. Do not use AskUserQuestion here.".into()),
        updated_permissions: Vec::new(),
    })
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
    let permission_allow = permission_allow(&a);
    if row.kind == "permission" && permission_allow.is_none() {
        return Err(ServiceError::BadRequest("allow, or choice allow, allow_always or deny, is required for a permission".into()));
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
                let allow = permission_allow.unwrap_or(false);
                let message = (!allow).then(|| a.text.clone().unwrap_or_else(|| "The user refused in the Nier interface.".into()));
                let updated_permissions = if allow && a.choice.as_deref() == Some(ALLOW_ALWAYS) { always_rules(&payload) } else { Vec::new() };
                tx.send(Decision { allow, message, updated_permissions }).is_ok()
            }
            None => false,
        },
        _ => {
            let text = format_question_answer(&payload, &a);
            workers::send_message(state, row.thread_id, &text).await.is_ok()
        }
    };
    let line = match (row.kind.as_str(), permission_allow) {
        ("permission", Some(true)) if a.choice.as_deref() == Some(ALLOW_ALWAYS) => "allowed always".to_string(),
        ("permission", Some(true)) => "allowed".to_string(),
        ("permission", _) => "denied".to_string(),
        _ => a.choice.clone().or(a.text.clone()).unwrap_or_default(),
    };
    crate::services::items::close_for_pending(state, id, &line).await?;
    Ok(AnswerOut { answered: true, delivered })
}

pub const ALLOW_ALWAYS: &str = "allow_always";

pub fn permission_allow(a: &AnswerIn) -> Option<bool> {
    match a.choice.as_deref() {
        Some("allow") | Some(ALLOW_ALWAYS) => Some(true),
        Some("deny") => Some(false),
        _ => a.allow,
    }
}

pub fn always_rules(payload: &Value) -> Vec<Value> {
    let suggested: Vec<Value> = payload.get("permission_suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
    if !suggested.is_empty() {
        return suggested;
    }
    let tool = payload.get("tool_name").and_then(Value::as_str);
    let command = payload.pointer("/tool_input/command").and_then(Value::as_str);
    match (tool, command) {
        (Some("Bash"), Some(c)) => vec![json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": c}], "behavior": "allow", "destination": "session"})],
        _ => Vec::new(),
    }
}

pub fn decision_json(d: &Decision) -> Value {
    let mut v = json!({"allow": d.allow});
    if let Some(m) = &d.message {
        v["message"] = json!(m);
    }
    if !d.updated_permissions.is_empty() {
        v["updated_permissions"] = json!(d.updated_permissions);
    }
    v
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
    fn ask_user_question_is_denied_with_a_pointer_to_the_question_verb() {
        let d = redirect_tool(&json!({"tool_name": "AskUserQuestion", "tool_input": {}})).unwrap();
        assert!(!d.allow);
        assert!(d.message.unwrap().contains("`question`"));
        assert!(redirect_tool(&json!({"tool_name": "Bash"})).is_none());
    }

    #[test]
    fn permission_summary_prefers_description_then_short_command() {
        let with = json!({"tool_name": "Bash", "tool_input": {"command": "ls", "description": "List files"}});
        assert_eq!(permission_summary(&with), "List files");
        let long = "x".repeat(100);
        let without = json!({"tool_name": "Bash", "tool_input": {"command": long}});
        assert_eq!(permission_summary(&without), format!("Run Bash: {}", "x".repeat(60)));
        assert_eq!(permission_summary(&json!({"tool_name": "Write", "tool_input": {"file_path": "/a/b"}})), "Use Write: /a/b");
    }

    #[test]
    fn choices_accept_strings_and_objects() {
        let d = json!({"choices": ["a", {"id": "b", "label": "Bee"}, {"label": "c"}, 5]});
        assert_eq!(normalize_choices(Some(&d)), vec![Choice { id: "a".into(), label: "a".into() }, Choice { id: "b".into(), label: "Bee".into() }, Choice { id: "c".into(), label: "c".into() }]);
        assert!(normalize_choices(None).is_empty());
    }

    #[test]
    fn allow_always_uses_the_suggestions_or_an_exact_bash_rule() {
        let with = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "ls:*"}], "behavior": "allow", "destination": "session"}]});
        assert_eq!(always_rules(&with)[0]["rules"][0]["ruleContent"], "ls:*");
        let bash = always_rules(&json!({"tool_name": "Bash", "tool_input": {"command": "make test"}}));
        assert_eq!(bash[0]["rules"][0]["ruleContent"], "make test");
        assert!(always_rules(&json!({"tool_name": "Write", "tool_input": {"file_path": "/x"}})).is_empty());
        let a = |c: &str| AnswerIn { allow: None, choice: Some(c.into()), text: None };
        assert_eq!((permission_allow(&a("allow_always")), permission_allow(&a("deny")), permission_allow(&a("nope"))), (Some(true), Some(false), None));
        assert_eq!(permission_allow(&AnswerIn { allow: Some(true), choice: None, text: None }), Some(true));
    }

    #[test]
    fn decision_shapes() {
        assert_eq!(decision_json(&Decision { allow: true, message: None, updated_permissions: vec![] }), json!({"allow": true}));
        assert_eq!(decision_json(&Decision { allow: false, message: Some("no".into()), updated_permissions: vec![] }), json!({"allow": false, "message": "no"}));
        let always = decision_json(&Decision { allow: true, message: None, updated_permissions: vec![json!({"type": "setMode"})] });
        assert_eq!(always["updated_permissions"][0]["type"], "setMode");
    }
}
