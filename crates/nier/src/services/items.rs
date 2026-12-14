use crate::AppState;
use crate::db::items::{self as q, By, ItemRow, NewItem};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::Append;
use crate::services::pending::{self, AnswerIn, Choice};
use crate::services::routing::{self, SimilarTopic};
use crate::services::stream::StreamMsg;
use crate::services::workers;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Selected {
    pub choice: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SourceRef {
    pub file: String,
    pub line: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RunView {
    pub state: String,
    pub exit_code: Option<i64>,
    pub log_path: Option<String>,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ClosedView {
    pub line: String,
    pub fail: bool,
    pub blocking: bool,
    pub log: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ItemResult {
    pub summary: String,
    pub name: Option<String>,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub created: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ItemView {
    pub id: i64,
    pub kind: String,
    pub text: String,
    pub short: String,
    pub topic_id: i64,
    pub thread_id: i64,
    pub blocking: bool,
    pub state: String,
    pub created: i64,
    pub choices: Vec<Choice>,
    pub allow_other: bool,
    pub cmd: Option<String>,
    pub name: Option<String>,
    pub what: Option<String>,
    pub sudo: bool,
    pub body: Option<String>,
    pub selected: Option<Selected>,
    pub source: Option<SourceRef>,
    pub run: Option<RunView>,
    pub closed: Option<ClosedView>,
    pub result: Option<ItemResult>,
    pub topic_closed: bool,
    pub questions: Option<serde_json::Value>,
    pub tool: Option<ToolView>,
    pub similar: Option<SimilarTopic>,
    /// `soon` for a La Poste message La Poste delivered to a topic: the lanes migration puts it in Soon; null for every other item.
    pub lane: Option<String>,
    pub laposte: Option<crate::services::laposte::LaposteView>,
    /// `person`: the person's to-do (Later, needs you); `agent`: a session's own to-do, shown with the topic's tasks.
    pub owner: String,
    /// `auto` for an item Nier made from a question or to-do left in a reply (the reply's event is `event_id`, the sentence is `body`); null otherwise.
    pub origin: Option<String>,
    pub event_id: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ToolView {
    pub name: String,
    pub input: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ItemAnswer {
    pub choice: Option<String>,
    pub note: Option<String>,
    #[serde(default)]
    pub answers: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub topic_id: Option<i64>,
    #[serde(default)]
    pub thread_id: Option<i64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub until: Option<i64>,
}

pub fn short_of(text: &str) -> String {
    let first = text.lines().next().unwrap_or("").trim();
    let cut: String = first.chars().take(80).collect();
    if first.chars().count() > 80 { format!("{cut}...") } else { cut }
}

pub fn normalized_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn proposal_verb(r: &ItemRow) -> Option<String> {
    let body: serde_json::Value = serde_json::from_str(r.body.as_deref()?).ok()?;
    body.get("verb")?.as_str().map(str::to_string)
}

pub async fn find_open_same(state: &AppState, n: &NewItem, verb: &str) -> ServiceResult<Option<ItemRow>> {
    let Some(topic_id) = n.topic_id else { return Ok(None) };
    let want = normalized_text(&n.text);
    let body = n.body.as_deref().map(normalized_text);
    Ok(q::open_of_kind(&state.pool, topic_id, &n.kind).await?.into_iter().find(|r| {
        normalized_text(&r.text) == want
            && r.owner == n.owner.as_str()
            && (n.kind != "proposal" || (proposal_verb(r).as_deref() == Some(verb) && r.target_topic_id == n.target_topic_id))
            && (n.kind != "route" || (r.target_topic_id == n.target_topic_id && r.name == n.name && r.body.as_deref().map(normalized_text) == body))
    }))
}

fn proposed_topic(r: &ItemRow) -> Option<(String, String)> {
    let body: serde_json::Value = serde_json::from_str(r.body.as_deref()?).ok()?;
    if body.get("verb")?.as_str()? != "propose-topic" {
        return None;
    }
    let data = body.get("data")?;
    Some((data.get("name")?.as_str()?.to_string(), data.get("goal").and_then(|g| g.as_str()).unwrap_or("").to_string()))
}

async fn similar_of(state: &AppState, r: &ItemRow) -> ServiceResult<Option<SimilarTopic>> {
    if r.state != "open" {
        return Ok(None);
    }
    match (r.kind.as_str(), r.target_topic_id, r.name.as_deref()) {
        ("route", None, Some(name)) => routing::similar_for(state, name, &format!("{} {}", r.text, r.body.as_deref().unwrap_or(""))).await,
        ("proposal", _, _) => match proposed_topic(r) {
            Some((name, goal)) => routing::similar_for(state, &name, &format!("{} {goal}", r.text)).await,
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

fn read_log(path: &Option<String>) -> Vec<String> {
    let Some(p) = path else { return Vec::new() };
    let text = std::fs::read_to_string(p).unwrap_or_default();
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let skip = lines.len().saturating_sub(200);
    lines.into_iter().skip(skip).collect()
}

const SCRIPT_TEXT_MAX: u64 = 65_536;

pub fn script_text(folder: &Path, cmd: &str) -> Option<String> {
    let path = Path::new(cmd).canonicalize().ok()?;
    let root = folder.canonicalize().ok()?;
    if !path.starts_with(&root) || !path.is_file() || std::fs::metadata(&path).ok()?.len() > SCRIPT_TEXT_MAX {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    (!text.trim().is_empty()).then_some(text)
}

pub async fn view(state: &AppState, r: ItemRow) -> ServiceResult<ItemView> {
    let choices: Vec<Choice> = r.choices_json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    let topic_closed = match r.topic_id {
        Some(t) => topics_q::get_topic(&state.pool, t).await?.is_some_and(|t| t.state == "done" || t.state == "archived"),
        None => false,
    };
    let log = read_log(&r.log_path);
    let mut body = r.body.clone().filter(|b| !b.trim().is_empty());
    if body.is_none() && r.kind == "script" && let (Some(cmd), Some(t)) = (r.cmd.as_deref(), r.topic_id) {
        if let Some(topic) = topics_q::get_topic(&state.pool, t).await? {
            body = script_text(Path::new(&topic.folder), cmd);
        }
    }
    let questions = match (r.kind.as_str(), r.pending_id) {
        ("question", Some(pid)) => crate::db::pending::get(&state.pool, pid)
            .await?
            .and_then(|p| serde_json::from_str::<serde_json::Value>(&p.payload_json).ok())
            .and_then(|p| p.get("questions").cloned()),
        _ => None,
    };
    let tool = match (r.kind.as_str(), r.pending_id) {
        ("permission", Some(pid)) => crate::db::pending::get(&state.pool, pid)
            .await?
            .and_then(|p| serde_json::from_str::<serde_json::Value>(&p.payload_json).ok())
            .and_then(|p| Some(ToolView { name: p.get("tool_name")?.as_str()?.to_string(), input: p.get("tool_input").cloned().unwrap_or(serde_json::Value::Null) })),
        _ => None,
    };
    let mut laposte = if r.laposte_mid.is_some() { r.body.as_deref().and_then(crate::services::laposte::parse_view) } else { None };
    if let Some(l) = laposte.as_mut() {
        l.expired = l.stage == "triage" && r.state == "open" && l.useful_until.is_some_and(|u| u < crate::db::now_ms() / 1000);
    }
    let similar = match &laposte {
        Some(l) => l.suggested.clone().filter(|_| r.state == "open"),
        None => similar_of(state, &r).await?,
    };
    if laposte.is_some() {
        body = None;
    }
    Ok(ItemView {
        id: r.id,
        kind: r.kind.clone(),
        text: r.text,
        short: r.short,
        topic_id: r.topic_id.unwrap_or(0),
        thread_id: r.thread_id.unwrap_or(0),
        blocking: r.blocking,
        state: r.state.clone(),
        created: r.created,
        choices,
        allow_other: r.allow_other,
        cmd: r.cmd,
        name: r.name,
        what: r.what,
        sudo: r.sudo,
        body,
        selected: (r.state == "selected").then(|| Selected { choice: r.choice.clone(), note: r.note.clone() }),
        source: r.source_file.zip(r.source_line).map(|(file, line)| SourceRef { file, line }),
        run: r.run_state.clone().map(|state| RunView { state, exit_code: r.exit_code, log_path: r.log_path.clone(), lines: log.clone() }),
        closed: (r.state == "closed").then(|| ClosedView { line: r.closed_line.clone().unwrap_or_default(), fail: r.closed_fail, blocking: r.blocking, log }),
        result: r.result_json.as_deref().and_then(|j| serde_json::from_str(j).ok()),
        topic_closed,
        questions,
        tool,
        similar,
        lane: r.lane,
        laposte,
        owner: r.owner,
        origin: r.origin,
        event_id: r.event_id,
    })
}

pub async fn publish(state: &AppState, row: ItemRow) -> ServiceResult<ItemView> {
    let v = view(state, row).await?;
    state.bus.send(StreamMsg::Item(v.clone()));
    Ok(v)
}

pub async fn create(state: &AppState, n: NewItem) -> ServiceResult<ItemView> {
    if n.blocking && let Some(topic_id) = n.topic_id {
        crate::services::slots::ensure_slot(state, topic_id).await?;
    }
    let row = q::insert(&state.pool, &n, now_ms()).await?;
    publish(state, row).await
}

pub async fn blocking_open(state: &AppState, thread_id: i64) -> ServiceResult<bool> {
    Ok(q::blocking_open_count(&state.pool, thread_id).await? > 0)
}

pub async fn list(state: &AppState, topic_id: Option<i64>, blocking: Option<bool>, include_closed: bool) -> ServiceResult<Vec<ItemView>> {
    let mut out = Vec::new();
    for r in q::list(&state.pool, topic_id, blocking, include_closed).await? {
        out.push(view(state, r).await?);
    }
    Ok(out)
}

pub const CLOSED_WINDOW_MS: i64 = 30 * 24 * 3600 * 1000;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ClosedItem {
    pub id: i64,
    pub kind: String,
    pub short: String,
    pub text: String,
    pub topic_id: i64,
    /// `closed` or `dismissed`.
    pub state: String,
    /// What closing it did ("applied: ...", "sent to fun", "replied"); `dismissed` for an item dismissed without one.
    pub line: String,
    pub fail: bool,
    /// `person`, `agent` or `nier`; null when no closer was recorded.
    pub by: Option<String>,
    pub owner: String,
    /// When it was closed (ms).
    pub at: i64,
}

pub async fn closed_recent(state: &AppState, topic_id: Option<i64>) -> ServiceResult<Vec<ClosedItem>> {
    let rows = q::ended_since(&state.pool, topic_id, now_ms() - CLOSED_WINDOW_MS).await?;
    Ok(rows
        .into_iter()
        .map(|r| ClosedItem {
            line: r.closed_line.unwrap_or_else(|| "dismissed".into()),
            id: r.id,
            kind: r.kind,
            short: r.short,
            text: r.text,
            topic_id: r.topic_id.unwrap_or(0),
            state: r.state,
            fail: r.closed_fail,
            by: r.closed_by,
            owner: r.owner,
            at: r.updated,
        })
        .collect())
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct TodoItemView {
    pub id: i64,
    pub kind: String,
    pub short: String,
    pub text: String,
    pub owner: String,
}

pub async fn open_todo(state: &AppState, topic_id: i64) -> ServiceResult<Vec<TodoItemView>> {
    Ok(q::list(&state.pool, Some(topic_id), None, false)
        .await?
        .into_iter()
        .filter(|r| r.state == "open" && (r.kind == "later" || r.kind == "check") && r.laposte_mid.is_none())
        .map(|r| TodoItemView { id: r.id, kind: r.kind, short: r.short, text: r.text, owner: r.owner })
        .collect())
}

pub async fn close_by_agent(state: &AppState, topic_id: i64, item_id: i64, text: &str) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, item_id).await?.filter(|r| r.topic_id == Some(topic_id));
    let Some(item) = item else {
        return Err(ServiceError::BadRequest("no such item in this topic".into()));
    };
    let question = item.kind == "question";
    if item.kind != "later" && item.kind != "check" && !(question && item.thread_id.is_some()) {
        return Err(ServiceError::BadRequest(format!("a {} item is closed by the user, not the agent", item.kind)));
    }
    if item.laposte_mid.is_some() {
        return Err(ServiceError::Forbidden(format!("item {item_id} is a La Poste message; only the user handles it")));
    }
    if let Some(file) = &item.source_file {
        return Err(ServiceError::Forbidden(format!("item {item_id} is a TODO line imported from {file}; only the user closes it: tell them it looks done")));
    }
    if item.state != "open" {
        if question {
            return view(state, item).await;
        }
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    if let (true, Some(pending_id)) = (question, item.pending_id) {
        pending::withdraw(state, pending_id, text).await?;
    }
    let verb = if question { "withdrawn" } else { "done" };
    q::close(&state.pool, item_id, &format!("{verb} by the agent: {text}"), false, By::Agent, now_ms()).await?;
    publish(state, q::get(&state.pool, item_id).await?.ok_or(ServiceError::NotFound)?).await
}

pub async fn outbox(state: &AppState, topic_id: i64) -> ServiceResult<Vec<ItemView>> {
    let mut out = Vec::new();
    for r in q::outbox(&state.pool, topic_id).await? {
        out.push(view(state, r).await?);
    }
    Ok(out)
}

pub async fn mirror_pending(state: &AppState, thread_id: i64, pending_id: i64, kind: &str, payload: &serde_json::Value) -> ServiceResult<()> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let text = if kind == "permission" { pending::permission_summary(payload) } else { payload.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string() };
    let mut choices = pending::normalize_choices(Some(payload));
    if kind == "permission" {
        choices = vec![
            Choice { id: "allow".into(), label: "Allow".into() },
            Choice { id: pending::ALLOW_ALWAYS.into(), label: pending::always_label(payload) },
            Choice { id: "deny".into(), label: "Deny".into() },
        ];
    }
    let item = NewItem {
        kind: kind.into(),
        short: short_of(&text),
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
    create(state, item).await?;
    Ok(())
}

pub async fn close_for_pending(state: &AppState, pending_id: i64, line: &str, by: By) -> ServiceResult<()> {
    if let Some(item) = q::by_pending(&state.pool, pending_id).await? {
        q::close(&state.pool, item.id, line, false, by, now_ms()).await?;
        if let Some(row) = q::get(&state.pool, item.id).await? {
            publish(state, row).await?;
        }
    }
    Ok(())
}

pub async fn answer(state: &AppState, id: i64, a: ItemAnswer, session: &str) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.state != "open" {
        return Err(ServiceError::Conflict("item is not open; undo it first".into()));
    }
    if let Some(pending_id) = item.pending_id {
        let body = if item.kind == "permission" {
            let allow = match a.choice.as_deref() {
                Some("allow") | Some("allow_always") => true,
                Some("deny") => false,
                _ => return Err(ServiceError::BadRequest("choice must be allow, allow_always or deny".into())),
            };
            AnswerIn { allow: Some(allow), choice: a.choice.clone(), text: a.note.clone(), answers: None }
        } else {
            AnswerIn { allow: None, choice: a.choice.clone(), text: a.note.clone(), answers: a.answers.clone() }
        };
        pending::answer(state, pending_id, body, session).await?;
        let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
        return view(state, row).await;
    }
    if item.kind == "route" {
        return answer_route(state, item, &a).await;
    }
    if item.laposte_mid.is_some() {
        return crate::services::laposte::answer(state, item, &a).await;
    }
    if a.choice.as_deref() == Some("accept") && crate::services::proposals::applies(&item) {
        return accept_proposal(state, item).await;
    }
    let choices: Vec<Choice> = item.choices_json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    if let Some(c) = &a.choice
        && !choices.is_empty()
        && !item.allow_other
        && !choices.iter().any(|x| &x.id == c)
    {
        return Err(ServiceError::BadRequest("choice is not one of the offered ones".into()));
    }
    if a.choice.is_none() && a.note.is_none() {
        return Err(ServiceError::BadRequest("choice or note is required".into()));
    }
    if item.blocking {
        state.disk.ensure_room()?;
    }
    if !q::select(&state.pool, id, a.choice.as_deref(), a.note.as_deref(), now_ms()).await? {
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if row.blocking && let Some(topic_id) = row.topic_id {
        deliver_now(state, topic_id, vec![row]).await?;
    } else {
        let r = publish(state, row).await?;
        return Ok(r);
    }
    let row = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    view(state, row).await
}

async fn accept_proposal(state: &AppState, item: ItemRow) -> ServiceResult<ItemView> {
    let mut out = crate::services::proposals::apply(state, &item, false).await?;
    if let (Some(slot), Some(topic_id)) = (crate::services::proposals::slot_of(&item), out.topic_id) {
        match crate::services::slots::place(state, topic_id, slot).await {
            Ok(_) => out.summary = format!("{}, in slot {slot}", out.summary),
            Err(e) => out.summary = format!("{} (slot {slot} not set: {e})", out.summary),
        }
    }
    let result = ItemResult { summary: out.summary.clone(), name: out.name.clone(), topic_id: out.topic_id, thread_id: out.thread_id, created: out.created };
    let json = serde_json::to_string(&result).map_err(|e| ServiceError::Internal(e.to_string()))?;
    if !q::close_with_result(&state.pool, item.id, &format!("applied: {}", out.summary), &json, By::Person, now_ms()).await? {
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

async fn answer_route(state: &AppState, item: ItemRow, a: &ItemAnswer) -> ServiceResult<ItemView> {
    match a.choice.as_deref() {
        Some("dismiss") => {
            if !q::close_with_result(&state.pool, item.id, "not sent", "null", By::Person, now_ms()).await? {
                return Err(ServiceError::Conflict("item is not open".into()));
            }
        }
        Some("send") => {
            let out = routing::send(state, &item, a.topic_id, a.text.as_deref()).await?;
            let result = ItemResult { summary: format!("sent to {}", out.name), name: Some(out.name.clone()), topic_id: Some(out.topic_id), thread_id: Some(out.thread_id), created: out.created };
            let json = serde_json::to_string(&result).map_err(|e| ServiceError::Internal(e.to_string()))?;
            q::close_with_result(&state.pool, item.id, &result.summary, &json, By::Person, now_ms()).await?;
        }
        _ => return Err(ServiceError::BadRequest("choice must be send or dismiss".into())),
    }
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

pub async fn preview(state: &AppState, id: i64) -> ServiceResult<String> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.kind != "proposal" {
        return Err(ServiceError::BadRequest("only a proposal has a preview".into()));
    }
    if !crate::services::proposals::applies(&item) {
        return Ok("this older proposal has nothing Nier applies; accepting tells the agent".into());
    }
    let summary = crate::services::proposals::apply(state, &item, true).await?.summary;
    Ok(match crate::services::proposals::slot_of(&item) {
        Some(slot) => format!("{summary}, and puts it in slot {slot}"),
        None => summary,
    })
}

pub async fn undo(state: &AppState, id: i64) -> ServiceResult<ItemView> {
    q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if !q::undo(&state.pool, id, now_ms()).await? {
        return Err(ServiceError::Conflict("item was already sent or is not selected".into()));
    }
    publish(state, q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?).await
}

pub async fn dismiss(state: &AppState, id: i64) -> ServiceResult<ItemView> {
    let item = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if item.pending_id.is_some() {
        return Err(ServiceError::Conflict("a worker waits for this item; answer it".into()));
    }
    if item.kind == "script" && item.state == "open" {
        return dismiss_script(state, item).await;
    }
    if item.laposte_mid.is_some() {
        return crate::services::laposte::dismiss(state, item).await;
    }
    if !q::dismiss(&state.pool, id, By::Person, now_ms()).await? {
        return Err(ServiceError::Conflict("item is already closed".into()));
    }
    publish(state, q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?).await
}

async fn dismiss_script(state: &AppState, item: ItemRow) -> ServiceResult<ItemView> {
    if item.run_state.is_some() {
        return Err(ServiceError::Conflict("the script ran or is running".into()));
    }
    let note = "the user chose not to run it now; do not run it yourself";
    if !q::select(&state.pool, item.id, Some("not run"), Some(note), now_ms()).await? {
        return Err(ServiceError::Conflict("item is already closed".into()));
    }
    let row = q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?;
    let delivered = match row.topic_id {
        Some(t) => deliver_now(state, t, vec![row]).await.is_ok(),
        None => false,
    };
    if !delivered {
        q::dismiss(&state.pool, item.id, By::Person, now_ms()).await?;
        tracing::warn!(item_id = item.id, "script dismissal could not be delivered to the agent");
    }
    publish(state, q::get(&state.pool, item.id).await?.ok_or(ServiceError::NotFound)?).await
}

pub fn result_line(r: &ItemRow) -> String {
    let choice = r.choice.clone().unwrap_or_default();
    match (&r.note, choice.is_empty()) {
        (Some(n), true) => format!("{}: {n}", r.short),
        (Some(n), false) => format!("{}: {choice} (note: {n})", r.short),
        (None, _) => format!("{}: {choice}", r.short),
    }
}

fn person_line(r: &ItemRow) -> Option<String> {
    let choices: Vec<Choice> = r.choices_json.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    let note = r.note.as_deref().filter(|n| !n.is_empty() && r.choice.as_deref() != Some("not run"));
    let said = match (r.kind.as_str(), r.choice.as_deref()) {
        ("script", Some("ran" | "failed")) => return None,
        ("script", Some("not run")) => "Not now".to_string(),
        (_, Some("done")) => "Done".to_string(),
        (_, Some(c)) => pending::choice_label(&choices, c),
        (_, None) => String::new(),
    };
    let tail = match (said.is_empty(), note) {
        (_, None) => said,
        (true, Some(n)) => n.to_string(),
        (false, Some(n)) => format!("{said} (note: {n})"),
    };
    Some(format!("Item #{}: {tail}", r.id))
}

fn context_line(r: &ItemRow) -> String {
    let rule = if r.kind == "script" && r.choice.as_deref() == Some("not run") { " Not run now: do not run it yourself." } else { "" };
    format!("Item #{} ({}): \"{}\".{rule}", r.id, r.kind, r.short)
}

/// The person's own choices, written as their answer, and what Nier itself says (script runs, what the item numbers are).
pub fn results_parts(rows: &[ItemRow]) -> (Option<String>, Option<String>) {
    let mine: Vec<String> = rows.iter().filter_map(person_line).collect();
    let ran: Vec<String> = rows.iter().filter(|r| person_line(r).is_none()).map(result_line).collect();
    let refs: Vec<String> = rows.iter().filter(|r| person_line(r).is_some()).map(context_line).collect();
    let list = |head: &str, lines: Vec<String>| (!lines.is_empty()).then(|| format!("{head}\n- {}", lines.join("\n- ")));
    let app: Vec<String> = [list("Scripts the user ran from Nier:", ran), list("The items the person's answers refer to:", refs)].into_iter().flatten().collect();
    (list("My answers in Nier:", mine), (!app.is_empty()).then(|| app.join("\n\n")))
}

pub fn results_block(rows: &[ItemRow]) -> String {
    let (mine, app) = results_parts(rows);
    [mine, app].into_iter().flatten().collect::<Vec<_>>().join("\n\n")
}

/// What Nier sends, as one message: the person's answers as their own words, then Nier's part under the app label.
pub fn results_sent(rows: &[ItemRow]) -> String {
    let (mine, app) = results_parts(rows);
    match mine {
        Some(m) => crate::services::workers::message_parts(&m, None, app.as_deref().into_iter().collect::<Vec<_>>().as_slice()),
        None => app.map(|a| crate::engine::from_app(&a)).unwrap_or_default(),
    }
}

pub async fn take_outbox_block(state: &AppState, topic_id: i64) -> ServiceResult<Option<(String, Vec<ItemRow>)>> {
    let rows: Vec<ItemRow> = q::outbox(&state.pool, topic_id).await?.into_iter().filter(|r| !r.blocking).collect();
    let rows = state.lanes.claim_free(rows);
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some((results_block(&rows), rows)))
}

pub fn results_event(thread_id: i64, block: &str, rows: &[ItemRow], sent_text: Option<&str>) -> Append {
    let items: Vec<_> = rows.iter().map(|r| json!({"id": r.id, "line": result_line(r)})).collect();
    let mut body = json!({"text": block.trim_end(), "items": items});
    if let Some(sent) = sent_text {
        body["sent_text"] = json!(sent);
    }
    Append { thread_id, kind: "results", role: "system", body, internal: false, source_uuid: None, ts: None }
}

pub async fn finalize_sent(state: &AppState, rows: &[ItemRow]) -> ServiceResult<()> {
    for r in rows {
        let line = result_line(r);
        q::close(&state.pool, r.id, &line, r.kind == "script" && r.choice.as_deref() == Some("failed"), By::Person, now_ms()).await?;
        if let Some(row) = q::get(&state.pool, r.id).await? {
            publish(state, row).await?;
        }
    }
    Ok(())
}

async fn thread_for(state: &AppState, topic_id: i64, rows: &[ItemRow]) -> ServiceResult<i64> {
    if let Some(t) = rows.iter().find_map(|r| r.thread_id) {
        return Ok(t);
    }
    let threads = topics_q::threads_of_topic(&state.pool, topic_id).await?;
    threads.iter().find(|t| t.state == "active" && !t.archived).or(threads.first()).map(|t| t.id).ok_or(ServiceError::NotFound)
}

pub async fn deliver_now(state: &AppState, topic_id: i64, rows: Vec<ItemRow>) -> ServiceResult<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    let thread_id = thread_for(state, topic_id, &rows).await?;
    let block = results_block(&rows);
    let sent = results_sent(&rows);
    workers::send_raw(state, thread_id, &sent, results_event(thread_id, &block, &rows, Some(&sent))).await?;
    finalize_sent(state, &rows).await?;
    Ok(rows.len())
}

pub async fn send_topic(state: &AppState, topic_id: i64) -> ServiceResult<usize> {
    topics_q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let rows = q::outbox(&state.pool, topic_id).await?;
    deliver_now(state, topic_id, rows).await
}

#[cfg(test)]
mod script_text_tests {
    use super::*;

    #[test]
    fn script_text_is_read_only_from_inside_the_topic_folder() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("12");
        std::fs::create_dir_all(folder.join("pending")).unwrap();
        std::fs::write(folder.join("pending/a.sh"), "#!/bin/bash\nid -u\n").unwrap();
        std::fs::write(folder.join("pending/empty.sh"), "  \n").unwrap();
        std::fs::write(d.path().join("outside.sh"), "echo hi").unwrap();
        assert_eq!(script_text(&folder, folder.join("pending/a.sh").to_str().unwrap()).as_deref(), Some("#!/bin/bash\nid -u\n"));
        assert_eq!(script_text(&folder, folder.join("pending/empty.sh").to_str().unwrap()), None);
        assert_eq!(script_text(&folder, d.path().join("outside.sh").to_str().unwrap()), None);
        assert_eq!(script_text(&folder, folder.join("pending/../../outside.sh").to_str().unwrap()), None);
        assert_eq!(script_text(&folder, folder.join("pending/missing.sh").to_str().unwrap()), None);
    }
}
