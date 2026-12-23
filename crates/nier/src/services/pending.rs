use crate::AppState;
use crate::util::text::clip_chars;
use crate::db::pending::{self as q, PendingRow};
use crate::db::items::{self as items_q, By, NewItem};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugContext, BugKind};
use crate::services::stream::StreamMsg;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use tokio::sync::oneshot;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;

#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct AnswerIn {
    pub allow: Option<bool>,
    pub choice: Option<String>,
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<BTreeMap<String, String>>,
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

pub use crate::services::model::item::Choice;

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

#[derive(Debug, Clone, Default)]
pub struct Decision {
    pub updated_permissions: Vec<Value>,
    pub allow: bool,
    pub message: Option<String>,
    pub updated_input: Option<Value>,
    pub interrupt: bool,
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

    pub fn take(&self, id: i64) -> Option<oneshot::Sender<Decision>> {
        self.map.lock().unwrap().remove(&id)
    }

    pub fn holds(&self, id: i64) -> bool {
        self.map.lock().unwrap().contains_key(&id)
    }
}

pub async fn open(state: &AppState, thread_id: i64, worker_id: Option<i64>, kind: &str, payload: &Value) -> ServiceResult<i64> {
    let id = q::insert(&state.pool, thread_id, worker_id, kind, &payload.to_string(), now_ms()).await?;
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id, kind: kind.to_string(), open: true });
    tracing::info!(target: "applog", component = "pending", thread = thread_id, worker = worker_id, pending = id, kind, "pending asked");
    mirror_pending(state, thread_id, id, kind, payload).await?;
    Ok(id)
}

pub async fn list_open(state: &AppState) -> ServiceResult<Vec<PendingView>> {
    Ok(q::list_open(&state.pool).await?.into_iter().map(PendingView::from).collect())
}

struct HoldGuard {
    state: AppState,
    id: i64,
    armed: bool,
}

/// How long a permission hook keeps trying to reach Nier again (a restart), and how long a restarted Nier waits for it before expiring what it held.
pub const HOOK_RECONNECT: std::time::Duration = std::time::Duration::from_secs(120);
pub const WHY_HOOK_GONE: &str = "the agent stopped waiting for it";
pub const WHY_WORKER_DEAD: &str = "the agent's session ended";
pub const WHY_NOT_ASKED_AGAIN: &str = "the agent did not ask again after Nier restarted";
pub const WHY_ANSWERED_IN_TERMINAL: &str = "it was answered or closed in the agent's terminal";
const DIALOG_AFTER_HOOK_MS: u64 = 3000;
const PREFACE_WAIT_MS: u64 = 8000;

pub fn held_by_hook(row: &PendingRow) -> bool {
    row.kind == "permission" || serde_json::from_str::<Value>(&row.payload_json).is_ok_and(|p| p.get("questions").is_some())
}

pub fn expired_notice(summary: &str, why: &str) -> String {
    format!("\"{summary}\" expired before you answered ({why}); ask the agent to run it again if it is still needed.")
}

async fn expire_one(state: &AppState, id: i64, why: &str) -> ServiceResult<()> {
    let Some(row) = q::get(&state.pool, id).await? else { return Ok(()) };
    expire(state, row, why).await
}

pub async fn expire(state: &AppState, row: PendingRow, why: &str) -> ServiceResult<()> {
    if !q::answer(&state.pool, row.id, &json!({"expired": why}).to_string(), "nier", now_ms()).await? {
        return Ok(());
    }
    state.pending_waiters.take(row.id);
    let (id, thread_id, kind) = (row.id, row.thread_id, row.kind.clone());
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id, kind, open: false });
    close_for_pending(state, id, "expired", crate::db::items::By::Nier).await?;
    let summary = PendingView::from(row).summary;
    let notice = crate::services::conversation::Append { thread_id, kind: "notice", role: "system", body: json!({"text": expired_notice(&summary, why)}), internal: false, source_uuid: None, ts: None };
    crate::services::conversation::append(state, notice).await?;
    Ok(())
}

pub async fn withdraw(state: &AppState, id: i64, reason: &str) -> ServiceResult<()> {
    let Some(row) = q::get(&state.pool, id).await? else { return Ok(()) };
    if q::answer(&state.pool, id, &json!({"withdrawn": reason}).to_string(), "agent", now_ms()).await? {
        state.pending_waiters.take(id);
        state.bus.send(StreamMsg::Pending { pending_id: id, thread_id: row.thread_id, kind: row.kind, open: false });
    }
    Ok(())
}

pub async fn expire_for_worker(state: &AppState, worker_id: i64) -> ServiceResult<()> {
    for row in q::list_open(&state.pool).await?.into_iter().filter(|r| r.worker_id == Some(worker_id) && held_by_hook(r)) {
        expire(state, row, WHY_WORKER_DEAD).await?;
    }
    Ok(())
}

pub async fn expire_unheld(state: &AppState) -> ServiceResult<usize> {
    let mut n = 0;
    for row in q::list_open(&state.pool).await? {
        if !held_by_hook(&row) || state.pending_waiters.holds(row.id) || (row.hook_lost && state.dialog_shown(row.thread_id).await) {
            continue;
        }
        expire(state, row, WHY_NOT_ASKED_AGAIN).await?;
        n += 1;
    }
    Ok(n)
}

impl Drop for HoldGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (state, id) = (self.state.clone(), self.id);
        tokio::spawn(async move {
            state.pending_waiters.take(id);
            tracing::warn!(target: "applog", component = "pending", pending = id, "permission hook lost");
            bugs::report_with(&state, BugKind::PermissionHookLost, None, &format!("permission hook of pending {id} ended without an answer"), BugContext::default().with("pending_id", id)).await;
            match keeps_form(&state, id).await {
                Ok(true) => return,
                Ok(false) => {}
                Err(e) => tracing::warn!(error = %e, pending_id = id, "a pending whose hook ended was not checked for an open dialog"),
            }
            if let Err(e) = expire_one(&state, id, WHY_HOOK_GONE).await {
                tracing::warn!(error = %e, pending_id = id, "a pending whose hook ended was not expired");
            }
        });
    }
}

async fn keeps_form(state: &AppState, id: i64) -> ServiceResult<bool> {
    let Some(row) = q::get(&state.pool, id).await? else { return Ok(false) };
    if row.answered.is_some() || row.kind != "question" || !held_by_hook(&row) { return Ok(false); }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(DIALOG_AFTER_HOOK_MS);
    loop {
        if state.dialog_shown(row.thread_id).await {
            q::set_hook_lost(&state.pool, id, true).await?;
            tracing::info!(target: "applog", component = "pending", pending = id, thread = row.thread_id, "form kept: hook ended, dialog still shown");
            return Ok(true);
        }
        if std::time::Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

pub const OVERTAKEN_LINE: &str = "overtaken by your message";

pub const ASK_TOOL: &str = "AskUserQuestion";

pub fn ask_form(payload: &Value) -> Option<Value> {
    if payload.get("tool_name").and_then(Value::as_str) != Some(ASK_TOOL) {
        return None;
    }
    let questions = payload.pointer("/tool_input/questions").and_then(Value::as_array).filter(|q| !q.is_empty())?;
    let text = match questions.len() {
        1 => questions[0].get("question").and_then(Value::as_str).unwrap_or("Question").to_string(),
        n => format!("{n} questions: {}", questions.iter().filter_map(|q| q.get("header").and_then(Value::as_str)).collect::<Vec<_>>().join(", ")),
    };
    Some(json!({"verb": "question", "text": text, "questions": questions, "blocking": true, "choices": [], "allow_other": true, "session_id": payload.get("session_id")}))
}

fn same_payload(row_json: &str, stored: &Value) -> bool {
    serde_json::from_str::<Value>(row_json).is_ok_and(|mut row| {
        if let Some(object) = row.as_object_mut() {
            object.remove("preface");
        }
        row == *stored
    })
}

fn spawn_preface(state: &AppState, thread_id: i64, pending_id: i64) {
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(e) = attach_preface(&state, thread_id, pending_id).await {
            tracing::warn!(target: "applog", component = "pending", pending = pending_id, thread = thread_id, error = %e, "the text above a question was not read from the pane");
        }
    });
}

async fn attach_preface(state: &AppState, thread_id: i64, pending_id: i64) -> ServiceResult<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(PREFACE_WAIT_MS);
    let text = loop {
        if let Some(text) = state.dialog_text(thread_id).await? {
            break text;
        }
        if std::time::Instant::now() >= deadline {
            tracing::info!(target: "applog", component = "pending", thread_id, pending = pending_id, reason = "dialog not seen on the pane within the wait", "no preface for the question");
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    if text.is_empty() {
        tracing::info!(target: "applog", component = "pending", thread_id, pending = pending_id, reason = "no text above the dialog", "no preface for the question");
        return Ok(());
    }
    if !q::set_preface(&state.pool, pending_id, &text).await? {
        tracing::info!(target: "applog", component = "pending", thread_id, pending = pending_id, reason = "the question was answered before its text was read", "no preface for the question");
        return Ok(());
    }
    if let Some(item) = items_q::by_pending(&state.pool, pending_id).await? {
        crate::services::items::publish(state, item).await?;
    }
    Ok(())
}

pub async fn hold_permission(state: &AppState, worker_thread: i64, worker_id: i64, payload: Value) -> ServiceResult<Decision> {
    let (kind, stored) = match ask_form(&payload) {
        Some(form) => ("question", form),
        None => ("permission", payload),
    };
    let stored_json = stored.to_string();
    let again = q::list_open(&state.pool).await?.into_iter().find(|r| r.worker_id == Some(worker_id) && r.kind == kind && same_payload(&r.payload_json, &stored) && !state.pending_waiters.holds(r.id));
    let (id, fresh) = match again {
        Some(row) => {
            q::set_hook_lost(&state.pool, row.id, false).await?;
            (row.id, false)
        }
        None => (q::insert(&state.pool, worker_thread, Some(worker_id), kind, &stored_json, now_ms()).await?, true),
    };
    let rx = state.pending_waiters.add(id);
    let mut guard = HoldGuard { state: state.clone(), id, armed: true };
    if fresh {
        state.bus.send(StreamMsg::Pending { pending_id: id, thread_id: worker_thread, kind: kind.into(), open: true });
        let tool = stored.get("tool_name").and_then(|t| t.as_str()).map(str::to_string);
        tracing::info!(target: "applog", component = "pending", thread = worker_thread, worker = worker_id, pending = id, kind, tool = tool.as_deref(), "pending asked");
        mirror_pending(state, worker_thread, id, kind, &stored).await?;
        if kind == "question" {
            spawn_preface(state, worker_thread, id);
        }
    }
    let decision = rx.await;
    guard.armed = false;
    decision.map_err(|_| ServiceError::Internal("pending was dropped".into()))
}

pub fn form_decision(payload: &Value, a: &AnswerIn) -> Decision {
    let questions = payload.get("questions").cloned().unwrap_or(Value::Null);
    match &a.answers {
        Some(answers) if !answers.is_empty() => Decision { allow: true, updated_input: Some(json!({"questions": questions, "answers": answers})), ..Default::default() },
        _ => Decision {
            allow: false,
            message: Some(match a.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                Some(t) => format!("The user did not pick answers and wrote instead: {t}"),
                None => "The user declined to answer these questions.".into(),
            }),
            ..Default::default()
        },
    }
}

pub fn form_answers_text(a: &AnswerIn) -> String {
    match &a.answers {
        Some(m) if !m.is_empty() => m.iter().map(|(q, v)| format!("{q} -> {v}")).collect::<Vec<_>>().join("; "),
        _ => a.text.clone().unwrap_or_else(|| "declined".into()),
    }
}

pub use crate::services::model::item::choice_label;

pub fn question_answer_text(id: i64, payload: &Value, a: &AnswerIn) -> String {
    let choices = normalize_choices(Some(payload));
    let mut parts = Vec::new();
    if let Some(c) = &a.choice {
        parts.push(choice_label(&choices, c));
    }
    if let Some(t) = &a.text {
        parts.push(t.clone());
    }
    format!("Answer to question #{id}: {}", parts.join(" / "))
}

pub fn question_context(id: i64, payload: &Value) -> String {
    format!("Question #{id} was: \"{}\"", payload.get("text").and_then(Value::as_str).unwrap_or(""))
}

fn form_questions(payload: &Value) -> Vec<&str> {
    let list = payload.get("questions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    list.iter().map(|q| q.get("question").and_then(Value::as_str).unwrap_or("")).collect()
}

pub fn form_context(id: i64, payload: &Value) -> String {
    let numbered: Vec<String> = form_questions(payload).iter().enumerate().map(|(i, q)| format!("{}. {q}", i + 1)).collect();
    format!("Question #{id} was a form:\n{}", numbered.join("\n"))
}

pub fn form_answers_paste(id: i64, payload: &Value, a: &AnswerIn) -> (Option<String>, String) {
    let questions = form_questions(payload);
    let context = form_context(id, payload);
    match &a.answers {
        Some(m) if !m.is_empty() => {
            let given: Vec<String> = questions.iter().enumerate().filter_map(|(i, q)| m.get(*q).map(|v| format!("{}: {v}", i + 1))).collect();
            (Some(format!("Answers to question #{id}: {}", given.join("; "))), context)
        }
        _ => (None, format!("{context}\nThe person did not pick answers: {}", a.text.as_deref().unwrap_or("declined"))),
    }
}

pub async fn answer(state: &AppState, id: i64, a: AnswerIn, session: &str) -> ServiceResult<AnswerOut> {
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if row.answered.is_some() {
        return Err(ServiceError::Conflict("already answered".into()));
    }
    let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
    let plan = crate::services::form_view::is_plan(&payload);
    let permission_allow = if plan { crate::services::form_view::plan_allows(a.choice.as_deref()).or_else(|| permission_allow(&a)) } else { permission_allow(&a) };
    if row.kind == "permission" && permission_allow.is_none() {
        return Err(ServiceError::BadRequest("allow, or choice allow, allow_always or deny, is required for a permission".into()));
    }
    let is_form = row.kind == "question" && payload.get("questions").is_some();
    if row.kind == "question" && a.choice.is_none() && a.text.is_none() && a.answers.is_none() {
        return Err(ServiceError::BadRequest("answers, choice or text is required for a question".into()));
    }
    state.disk.ensure_room()?;
    let stored = serde_json::to_string(&a).map_err(|e| ServiceError::Internal(e.to_string()))?;
    if !q::answer(&state.pool, id, &stored, session, now_ms()).await? {
        return Err(ServiceError::Conflict("already answered".into()));
    }
    state.bus.send(StreamMsg::Pending { pending_id: id, thread_id: row.thread_id, kind: row.kind.clone(), open: false });
    let delivered = match row.kind.as_str() {
        "permission" => match state.pending_waiters.take(id) {
            Some(tx) => {
                let allow = permission_allow.unwrap_or(false);
                let message = (!allow).then(|| a.text.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| if plan { crate::services::form_view::PLAN_KEEP_PLANNING.into() } else { "The user refused in the Nier interface.".into() }));
                let always = allow && a.choice.as_deref() == Some(ALLOW_ALWAYS);
                let updated_permissions = if always { always_rules(&payload) } else { Vec::new() };
                if always && let Err(e) = remember_rules(state, row.thread_id, &payload).await {
                    tracing::warn!(error = %e, pending_id = id, "allow always rules were not saved for the topic");
                }
                let sent = tx.send(Decision { allow, message, updated_permissions, updated_input: None, interrupt: false }).is_ok();
                if sent && allow && plan && let Some(key) = crate::services::form_view::plan_dialog_key(a.choice.as_deref()) {
                    crate::services::plan_dialog::close_after_allow(state, row.thread_id, key);
                }
                if sent && allow && let Some(note) = a.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                    let text = format!("Comment on the permission you just got: {note}");
                    if let Err(e) = state.send_message(row.thread_id, &text).await {
                        tracing::warn!(error = %e, pending_id = id, "comment on an allowed permission was not delivered");
                    }
                }
                sent
            }
            None => false,
        },
        "question" if is_form => match state.pending_waiters.take(id) {
            Some(tx) => tx.send(form_decision(&payload, &a)).is_ok(),
            None => {
                if row.hook_lost && let Err(e) = state.dismiss_dialog(row.thread_id).await {
                    tracing::warn!(error = %e, pending_id = id, "the question dialog was not closed before the answers were sent");
                }
                let (paste, context) = form_answers_paste(id, &payload, &a);
                match paste {
                    Some(text) => state.send_with_context(row.thread_id, &text, &context).await.is_ok(),
                    None => state.send_from_app(row.thread_id, &context).await.is_ok(),
                }
            }
        },
        _ => {
            let text = question_answer_text(id, &payload, &a);
            state.send_with_context(row.thread_id, &text, &question_context(id, &payload)).await.is_ok()
        }
    };
    let line = match (row.kind.as_str(), permission_allow) {
        ("permission", Some(true)) if a.choice.as_deref() == Some(ALLOW_ALWAYS) => "allowed always".to_string(),
        ("permission", Some(true)) => "allowed".to_string(),
        ("permission", Some(false)) if plan => "kept planning".to_string(),
        ("permission", _) => "denied".to_string(),
        _ if is_form => form_answers_text(&a),
        _ => a.choice.clone().or(a.text.clone()).unwrap_or_default(),
    };
    let decision = match permission_allow {
        Some(true) => "allow",
        Some(false) => "deny",
        None => "answer",
    };
    tracing::info!(target: "applog", component = "pending", thread = row.thread_id, worker = row.worker_id, pending = id, kind = row.kind.as_str(), decision, delivered, ms_waited = (now_ms() - row.created).max(0), "pending answered");
    close_for_pending(state, id, &line, crate::db::items::By::Person).await?;
    Ok(AnswerOut { answered: true, delivered })
}

async fn remember_rules(state: &AppState, thread_id: i64, payload: &Value) -> ServiceResult<()> {
    let thread = crate::db::topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    crate::services::perm_rules::record(state, thread.topic_id, &always_rule_strings(payload)).await
}

pub const ALLOW_ALWAYS: &str = "allow_always";

pub fn permission_allow(a: &AnswerIn) -> Option<bool> {
    match a.choice.as_deref() {
        Some("allow") | Some(ALLOW_ALWAYS) => Some(true),
        Some("deny") => Some(false),
        _ => a.allow,
    }
}

fn rule_string(tool: &str, content: Option<&str>) -> String {
    match content.filter(|c| !c.is_empty()) {
        Some(c) => format!("{tool}({c})"),
        None => tool.to_string(),
    }
}

pub fn always_rules(payload: &Value) -> Vec<Value> {
    let suggested: Vec<Value> = payload.get("permission_suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
    if !suggested.is_empty() {
        return suggested
            .into_iter()
            .map(|mut s| {
                if s.is_object() {
                    s["destination"] = json!("session");
                }
                s
            })
            .collect();
    }
    let tool = payload.get("tool_name").and_then(Value::as_str);
    let command = payload.pointer("/tool_input/command").and_then(Value::as_str);
    match (tool, command) {
        (Some("Bash"), Some(c)) => vec![json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": c}], "behavior": "allow", "destination": "session"})],
        _ => Vec::new(),
    }
}

pub fn always_rule_strings(payload: &Value) -> Vec<String> {
    always_rules(payload)
        .iter()
        .filter(|s| s.get("type").and_then(Value::as_str) == Some("addRules") && s.get("behavior").and_then(Value::as_str).is_none_or(|b| b == "allow"))
        .flat_map(|s| s.get("rules").and_then(Value::as_array).cloned().unwrap_or_default())
        .filter_map(|r| Some(rule_string(r.get("toolName").and_then(Value::as_str)?, r.get("ruleContent").and_then(Value::as_str))))
        .collect()
}

pub fn always_label(payload: &Value) -> String {
    let rules = always_rule_strings(payload);
    if let Some(domain) = rules.iter().find_map(|r| r.strip_prefix("WebFetch(domain:").and_then(|d| d.strip_suffix(')'))) {
        return format!("Allow always for the domain {domain}");
    }
    if !rules.is_empty() {
        return clip_chars(&format!("Allow always: {}", rules.join(", ")), 70);
    }
    let suggested = payload.get("permission_suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
    let dirs: Vec<&str> = suggested
        .iter()
        .filter(|s| s.get("type").and_then(Value::as_str) == Some("addDirectories"))
        .flat_map(|s| s.get("directories").and_then(Value::as_array).into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    match suggested.iter().find(|s| s.get("type").and_then(Value::as_str) == Some("setMode")).and_then(|s| s.get("mode").and_then(Value::as_str)) {
        Some("acceptEdits") if !dirs.is_empty() => clip_chars(&format!("Allow always: edits in {} for this session", dirs.join(", ")), 70),
        Some("acceptEdits") => "Allow always: edits for this session".into(),
        Some(mode) => clip_chars(&format!("Allow always: mode {mode} for this session"), 70),
        None => "Allow always: no rule to remember, same as Allow".into(),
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
    if let Some(i) = &d.updated_input {
        v["updated_input"] = i.clone();
    }
    if d.interrupt {
        v["interrupt"] = json!(true);
    }
    v
}

pub async fn mirror_pending(state: &AppState, thread_id: i64, pending_id: i64, kind: &str, payload: &serde_json::Value) -> ServiceResult<()> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let text = if kind == "permission" { permission_summary(payload) } else { payload.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string() };
    let mut choices = normalize_choices(Some(payload));
    if kind == "permission" && crate::services::form_view::is_plan(payload) {
        choices = crate::services::form_view::PLAN_CHOICES.iter().map(|(id, label, _)| Choice { id: (*id).into(), label: (*label).into() }).collect();
    } else if kind == "permission" {
        choices = vec![
            Choice { id: "allow".into(), label: "Allow".into() },
            Choice { id: ALLOW_ALWAYS.into(), label: always_label(payload) },
            Choice { id: "deny".into(), label: "Deny".into() },
        ];
    }
    let item = NewItem {
        kind: kind.into(),
        short: crate::services::items::short_of(&text),
        text,
        topic_id: Some(thread.topic_id),
        thread_id: Some(thread_id),
        blocking: true,
        choices_json: (!choices.is_empty()).then(|| serde_json::to_string(&choices).unwrap_or_default()),
        allow_other: payload.get("allow_other").and_then(|v| v.as_bool()).unwrap_or(true),
        pending_id: Some(pending_id),
        cmd: (kind == "permission").then(|| payload.pointer("/tool_input/command").and_then(|c| c.as_str()).map(str::to_string)).flatten(),
        ..Default::default()
    };
    crate::services::items::create(state, item).await?;
    if let Some(row) = q::get(&state.pool, pending_id).await?
        && let Some(answer) = row.answer_json.as_deref().filter(|_| row.answered.is_some())
    {
        let line = if answer.contains("overtaken") { OVERTAKEN_LINE } else { "closed" };
        close_for_pending(state, pending_id, line, By::Person).await?;
    }
    Ok(())
}

pub async fn close_for_pending(state: &AppState, pending_id: i64, line: &str, by: By) -> ServiceResult<()> {
    if let Some(item) = items_q::by_pending(&state.pool, pending_id).await? {
        items_q::close(&state.pool, item.id, line, false, by, now_ms()).await?;
        if let Some(row) = items_q::get(&state.pool, item.id).await? {
            crate::services::items::publish(state, row).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_persons_question_answer_holds_only_their_choice_and_words() {
        let p = json!({"text": "Which db?", "choices": [{"id": "sqlite", "label": "SQLite"}]});
        let a = AnswerIn { allow: None, choice: Some("sqlite".into()), text: Some("because".into()), answers: None };
        assert_eq!(question_answer_text(12, &p, &a), "Answer to question #12: SQLite / because");
        assert_eq!(question_context(12, &p), "Question #12 was: \"Which db?\"");
    }

    #[test]
    fn a_closed_forms_answers_are_numbered_and_its_questions_stay_in_the_context() {
        let p = json!({"questions": [{"question": "Pick a color?"}, {"question": "Fruits?"}]});
        let answers: BTreeMap<String, String> = [("Pick a color?".to_string(), "Blue".to_string()), ("Fruits?".to_string(), "Apple, Pear".to_string())].into();
        let (paste, context) = form_answers_paste(7, &p, &AnswerIn { answers: Some(answers), ..Default::default() });
        assert_eq!(paste.as_deref(), Some("Answers to question #7: 1: Blue; 2: Apple, Pear"));
        assert_eq!(context, "Question #7 was a form:\n1. Pick a color?\n2. Fruits?");
        let (paste, context) = form_answers_paste(7, &p, &AnswerIn { text: Some("let's talk".into()), ..Default::default() });
        assert_eq!(paste, None);
        assert!(context.ends_with("The person did not pick answers: let's talk"));
    }

    #[test]
    fn a_form_with_its_preface_is_still_the_form_the_hook_asks_again() {
        let form = json!({"verb": "question", "text": "Which?", "questions": [{"question": "Which?"}]});
        let mut stored = form.clone();
        stored["preface"] = json!("Two proposals.");
        assert!(same_payload(&stored.to_string(), &form));
        assert!(same_payload(&form.to_string(), &form));
        let mut other = form.clone();
        other["text"] = json!("Else?");
        assert!(!same_payload(&stored.to_string(), &other));
    }

    #[test]
    fn ask_user_question_becomes_a_form_answered_through_updated_input() {
        let qs = json!([{"question": "Pick a color?", "header": "Color", "options": [{"label": "Red"}, {"label": "Blue"}], "multiSelect": false}, {"question": "Fruits?", "header": "Fruit", "options": [{"label": "Apple"}, {"label": "Pear"}], "multiSelect": true}]);
        let form = ask_form(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": qs}})).unwrap();
        assert_eq!(form["text"], "2 questions: Color, Fruit");
        assert_eq!(form["questions"], qs);
        assert!(ask_form(&json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).is_none());
        assert!(ask_form(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": []}})).is_none());
        let answers: BTreeMap<String, String> = [("Pick a color?".to_string(), "Blue".to_string()), ("Fruits?".to_string(), "Apple, Pear".to_string())].into();
        let d = form_decision(&form, &AnswerIn { answers: Some(answers), ..Default::default() });
        assert!(d.allow);
        let v = decision_json(&d);
        assert_eq!(v["updated_input"]["questions"], qs);
        assert_eq!(v["updated_input"]["answers"]["Fruits?"], "Apple, Pear");
        let declined = form_decision(&form, &AnswerIn { text: Some("let's talk".into()), ..Default::default() });
        assert!(!declined.allow && declined.message.unwrap().contains("let's talk"));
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
        let local = json!({"tool_name": "Bash", "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "ls:*"}], "behavior": "allow", "destination": "localSettings"}]});
        assert_eq!(always_rules(&local)[0]["destination"], "session");
        let others = json!({"tool_name": "Bash", "permission_suggestions": [{"type": "addDirectories", "directories": ["/tmp"], "destination": "userSettings"}, {"type": "setMode", "mode": "acceptEdits", "destination": "projectSettings"}, {"type": "removeRules", "rules": [], "behavior": "deny", "destination": "localSettings"}]});
        assert!(always_rules(&others).iter().all(|s| s["destination"] == "session"), "{:?}", always_rules(&others));
        assert_eq!(always_rules(&others)[1]["mode"], "acceptEdits");
        let bash = always_rules(&json!({"tool_name": "Bash", "tool_input": {"command": "make test"}}));
        assert_eq!(bash[0]["rules"][0]["ruleContent"], "make test");
        assert!(always_rules(&json!({"tool_name": "Write", "tool_input": {"file_path": "/x"}})).is_empty());
        let a = |c: &str| AnswerIn { allow: None, choice: Some(c.into()), text: None, answers: None };
        assert_eq!((permission_allow(&a("allow_always")), permission_allow(&a("deny")), permission_allow(&a("nope"))), (Some(true), Some(false), None));
        assert_eq!(permission_allow(&AnswerIn { allow: Some(true), choice: None, text: None, answers: None }), Some(true));
    }

    #[test]
    fn decision_shapes() {
        assert_eq!(decision_json(&Decision { allow: true, message: None, updated_permissions: vec![], updated_input: None, interrupt: false }), json!({"allow": true}));
        assert_eq!(decision_json(&Decision { allow: false, message: Some("no".into()), updated_permissions: vec![], updated_input: None, interrupt: false }), json!({"allow": false, "message": "no"}));
        let always = decision_json(&Decision { allow: true, message: None, updated_permissions: vec![json!({"type": "setMode"})], updated_input: None, interrupt: false });
        assert_eq!(always["updated_permissions"][0]["type"], "setMode");
    }
}
