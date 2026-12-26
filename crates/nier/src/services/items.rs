use crate::AppState;
use crate::db::items::{self as q, By, ItemRow, NewItem};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::Append;
use crate::services::model::item::{Choice, SimilarTopic, choice_label};
use crate::services::model::task::TaskState;
use crate::services::stream::StreamMsg;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;

pub use crate::services::model::item::{Selected, SourceRef, RunView, ClosedView, ItemResult, ItemView, ToolView, WaitView};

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
        ("route", None, Some(name)) => crate::services::topic_match::similar_for(state, name, &format!("{} {}", r.text, r.body.as_deref().unwrap_or(""))).await,
        ("proposal", _, _) => match proposed_topic(r) {
            Some((name, goal)) => crate::services::topic_match::similar_for(state, &name, &format!("{} {goal}", r.text)).await,
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

fn read_log(path: &Option<String>) -> Vec<String> {
    let Some(p) = path else { return Vec::new() };
    let bytes = std::fs::read(p).unwrap_or_default();
    let lines: Vec<String> = String::from_utf8_lossy(&bytes).lines().map(str::to_string).collect();
    let skip = lines.len().saturating_sub(200);
    lines.into_iter().skip(skip).collect()
}

const SCRIPT_TEXT_MAX: u64 = 65_536;

const NOTHING_RAN: &str = if cfg!(windows) { "The administrator window was refused, so nothing ran." } else { "The password window was closed, so nothing ran." };

pub fn script_text(folder: &Path, cmd: &str) -> Option<String> {
    let path = crate::platform::dirs::canonical(Path::new(cmd)).ok()?;
    let root = crate::platform::dirs::canonical(folder).ok()?;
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
    let form = match (r.kind.as_str(), r.pending_id) {
        ("question", Some(pid)) => crate::db::pending::get(&state.pool, pid).await?.and_then(|p| serde_json::from_str::<serde_json::Value>(&p.payload_json).ok()),
        _ => None,
    };
    let questions = form.as_ref().and_then(|p| p.get("questions").cloned());
    let preface = form.as_ref().and_then(|p| p.get("preface")?.as_str().map(str::to_string));
    let payload = match (r.kind.as_str(), r.pending_id) {
        ("permission", Some(pid)) => crate::db::pending::get(&state.pool, pid).await?.and_then(|p| serde_json::from_str::<serde_json::Value>(&p.payload_json).ok()),
        _ => None,
    };
    let tool = payload.as_ref().and_then(|p| Some(ToolView { name: p.get("tool_name")?.as_str()?.to_string(), input: p.get("tool_input").cloned().unwrap_or(serde_json::Value::Null) }));
    let plain = payload.as_ref().and_then(crate::services::form_view::permission_plain);
    let plan = payload.as_ref().and_then(crate::services::form_view::plan_text);
    let mut laposte = if r.laposte_mid.is_some() { r.body.as_deref().and_then(crate::services::model::laposte::parse_view) } else { None };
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
    let wait = crate::services::item_wait::view(state, &r, now_ms()).await?;
    Ok(ItemView {
        wait,
        after: r.after(),
        task_state: r.is_task().then(|| if r.task_state.as_deref() == Some("run") { TaskState::Run } else { TaskState::Todo }),
        progress: r.progress.and_then(|p| u8::try_from(p).ok()),
        task_note: r.task_note.clone(),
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
        run_note: (r.state == "open" && r.run_state.as_deref() == Some("cancelled")).then(|| NOTHING_RAN.to_string()),
        run: r.run_state.clone().filter(|s| s != "cancelled").map(|state| RunView { state, exit_code: r.exit_code, log_path: r.log_path.clone(), lines: log.clone() }),
        closed: (r.state == "closed").then(|| ClosedView { line: r.closed_line.clone().unwrap_or_default(), fail: r.closed_fail, blocking: r.blocking, log }),
        result: r.result_json.as_deref().and_then(|j| serde_json::from_str(j).ok()),
        topic_closed,
        questions,
        preface,
        tool,
        plain,
        plan,
        similar,
        lane: r.lane,
        laposte,
        owner: r.owner,
        origin: r.origin,
        event_id: r.event_id,
    })
}

pub async fn publish(state: &AppState, row: ItemRow) -> ServiceResult<ItemView> {
    let checklist = row.thread_id.filter(|_| row.is_task());
    let ended = crate::services::item_wait::is_over(&row);
    let v = view(state, row).await?;
    state.bus.send(StreamMsg::Item(v.clone()));
    if let Some(thread_id) = checklist {
        crate::services::tasks::publish(state, thread_id).await;
    }
    if ended {
        for next in crate::db::item_links::open_dependents(&state.pool, v.id).await? {
            state.bus.send(StreamMsg::Item(view(state, next).await?));
        }
    }
    Ok(v)
}

pub async fn create(state: &AppState, n: NewItem) -> ServiceResult<ItemView> {
    if n.blocking && let Some(topic_id) = n.topic_id {
        crate::services::slots::ensure_slot(state, topic_id).await?;
    }
    let mut row = q::insert(&state.pool, &n, now_ms()).await?;
    if row.kind == "question" {
        crate::db::item_links::note_during(&state.pool, row.id).await?;
        row = q::get(&state.pool, row.id).await?.ok_or(ServiceError::NotFound)?;
    }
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

/// `origin` of a task from a checklist: the agent ending it does not list it under Closed.
pub const TASK_ORIGIN: &str = "task";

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
    /// A script whose last run failed, which can be run again.
    pub can_run_again: bool,
    /// Running it again asks for the password first.
    pub sudo: bool,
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
        .filter(|r| r.origin.as_deref() != Some(TASK_ORIGIN) || r.closed_by.as_deref() == Some(By::Person.as_str()))
        .map(|r| ClosedItem {
            can_run_again: r.state == "closed" && r.failed_script(),
            sudo: r.sudo,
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
    pub wait: Option<String>,
}

pub async fn open_todo(state: &AppState, topic_id: i64) -> ServiceResult<Vec<TodoItemView>> {
    let now = now_ms();
    let mut out = Vec::new();
    for r in q::list(&state.pool, Some(topic_id), None, false).await? {
        if r.state == "open" && (r.kind == "later" || r.kind == "check") && r.laposte_mid.is_none() {
            let wait = crate::services::item_wait::describe(state, &r, now).await?;
            out.push(TodoItemView { id: r.id, kind: r.kind, short: r.short, text: r.text, owner: r.owner, wait });
        }
    }
    out.sort_by_key(|i| i.wait.as_deref() != Some("due"));
    Ok(out)
}

pub async fn outbox(state: &AppState, topic_id: i64) -> ServiceResult<Vec<ItemView>> {
    let mut out = Vec::new();
    for r in q::outbox(&state.pool, topic_id).await? {
        out.push(view(state, r).await?);
    }
    Ok(out)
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
        (_, Some(c)) => choice_label(&choices, c),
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
        Some(m) => crate::services::message::message_parts(&m, None, app.as_deref().into_iter().collect::<Vec<_>>().as_slice()),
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
    let items: Vec<_> = rows
        .iter()
        .map(|r| {
            let mut item = json!({"id": r.id, "line": result_line(r)});
            if r.kind == "script" && r.choice.as_deref() == Some("failed") {
                item["script_failed"] = json!(true);
                item["sudo"] = json!(r.sudo);
            }
            item
        })
        .collect();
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
    // A message being accepted may already carry one of these rows.
    let claimed = Claimed { state, rows: state.lanes.claim_free(rows) };
    if claimed.rows.is_empty() {
        return Ok(0);
    }
    send_results(state, topic_id, &claimed.rows).await
}

/// Released when dropped: the request that sends the rows can be given up at any moment.
struct Claimed<'a> {
    state: &'a AppState,
    rows: Vec<ItemRow>,
}

impl Drop for Claimed<'_> {
    fn drop(&mut self) {
        self.state.lanes.release(&self.rows);
    }
}

async fn send_results(state: &AppState, topic_id: i64, rows: &[ItemRow]) -> ServiceResult<usize> {
    let thread_id = thread_for(state, topic_id, rows).await?;
    let block = results_block(rows);
    let sent = results_sent(rows);
    state.send_raw(thread_id, &sent, results_event(thread_id, &block, rows, Some(&sent))).await?;
    finalize_sent(state, rows).await?;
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

pub fn source_line_open(file: &str, raw: Option<&str>) -> bool {
    let path = std::path::Path::new(file);
    let Some(raw) = raw.filter(|_| path.is_absolute()) else { return true };
    match std::fs::read_to_string(path) {
        Ok(text) => text.lines().any(|l| l == raw),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}
