use crate::AppState;
use crate::db::items::{self as items_q, NewItem, Owner};
use crate::db::now_ms;
use crate::db::topics as topics_q;
use crate::db::workers::WorkerRow;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugContext, BugKind};
use crate::services::conversation::{self, Append};
use crate::services::item_wait::{self, WaitIn};
use crate::services::{items, pending};
use crate::services::stream::StreamMsg;
use serde_json::{Value, json};
use std::path::Path;

pub use crate::services::model::verb::{REGISTRY, Verb};

pub const MAX_TEXT: usize = 2000;

pub fn validate(verb: &Verb, text: &str, data: Option<&Value>) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("text is required".into());
    }
    if text.chars().count() > MAX_TEXT {
        return Err(format!("text is longer than {MAX_TEXT} characters"));
    }
    for key in verb.required {
        let value = data.and_then(|d| d.get(*key));
        let present = match value {
            Some(Value::String(s)) => !s.trim().is_empty(),
            Some(Value::Array(a)) => !a.is_empty(),
            Some(Value::Null) | None => false,
            Some(_) => true,
        };
        if !present {
            return Err(format!("data.{key} is required for {}", verb.name));
        }
    }
    if verb.name == "propose-kind" && !matches!(data.and_then(|d| d.get("kind")).and_then(Value::as_str), Some("area" | "task" | "general")) {
        return Err("data.kind must be area, task or general".into());
    }
    if verb.name == "propose-session-sort" {
        let action = data.and_then(|d| d.get("action")).and_then(Value::as_str).unwrap_or("");
        let target = data.and_then(|d| d.get("target")).and_then(Value::as_str);
        crate::services::sort_sessions::validate_session_action(action, target)?;
    }
    if verb.name == "task-update" && item_id_of(data).is_none() {
        return Err("data.id must be a task number".into());
    }
    if matches!(verb.name, "item-done" | "todo-wait") && item_id_of(data).is_none() {
        return Err("data.id must be an item id".into());
    }
    if verb.name == "todo-for-me" {
        WaitIn::from_data(data)?;
    }
    if verb.name == "todo-wait" && WaitIn::from_data(data)?.is_empty() {
        return Err("give data.not_before or data.after_item (null clears)".into());
    }
    if verb.name == "run-script" && let Some(cmd) = data.and_then(|d| d.get("cmd")).and_then(Value::as_str) {
        if !cmd.starts_with('/') && !Path::new(cmd).is_absolute() {
            return Err("data.cmd must be an absolute path".into());
        }
        crate::services::topic_files::check_script_path(Path::new(cmd)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn item_id_of(data: Option<&Value>) -> Option<i64> {
    match data?.get("id")? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn script_name(cmd: &str) -> String {
    // A Windows user folder often holds a space, so a file that exists is the whole program.
    let program = if cfg!(windows) && Path::new(cmd).is_file() { cmd } else { cmd.split_whitespace().next().unwrap_or(cmd) };
    program.rsplit(std::path::is_separator).next().unwrap_or(program).to_string()
}

pub use crate::services::model::verb::lookup;

async fn kind_target_of(state: &AppState, worker: &WorkerRow, verb: &str, data: Option<&Value>) -> ServiceResult<Option<(i64, String)>> {
    if verb != "propose-kind" {
        return Ok(None);
    }
    let thread = topics_q::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let reference = match data.and_then(|d| d.get("topic")) {
        None | Some(Value::Null) => thread.topic_id.to_string(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(_) => return Err(ServiceError::BadRequest("data.topic must be a topic id or exact name".into())),
    };
    let target = crate::services::agent::resolve_topic(state, &reference).await.map_err(|e| match e {
        ServiceError::NotFound => ServiceError::BadRequest(format!("data.topic {reference} is not a topic; topic_list gives the ids")),
        other => other,
    })?;
    Ok(Some((target.id, target.name)))
}

async fn item_verb(state: &AppState, worker: &WorkerRow, verb: &str, text: &str, data: Option<&Value>, mut body: Value) -> ServiceResult<Value> {
    let id = item_id_of(data).ok_or_else(|| ServiceError::BadRequest("data.id must be an item id".into()))?;
    let thread = topics_q::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let mut out = json!({"shown": true, "item_id": id});
    if verb == "todo-wait" {
        let input = WaitIn::from_data(data).map_err(ServiceError::BadRequest)?;
        out["wait"] = json!(rewait(state, thread.topic_id, id, &input).await?);
    } else {
        crate::services::item_actions::close_by_agent(state, thread.topic_id, id, text).await?;
    }
    body["item_id"] = json!(id);
    announce(state, worker.thread_id, verb, text, body).await?;
    Ok(out)
}

async fn announce(state: &AppState, thread_id: i64, verb: &str, text: &str, body: Value) -> ServiceResult<()> {
    conversation::append(state, Append { thread_id, kind: "button", role: "assistant", body, internal: false, source_uuid: None, ts: None }).await?;
    state.bus.send(StreamMsg::Button { thread_id, verb: verb.to_string(), text: text.to_string() });
    Ok(())
}

async fn rewait(state: &AppState, topic_id: i64, id: i64, input: &WaitIn) -> ServiceResult<Option<String>> {
    let row = items_q::get(&state.pool, id).await?.filter(|r| r.topic_id == Some(topic_id));
    let row = row.ok_or_else(|| ServiceError::BadRequest("no such item in this topic".into()))?;
    let row = item_wait::set(state, &row, input).await?;
    items::publish(state, row.clone()).await?;
    item_wait::describe(state, &row, now_ms()).await
}

struct Made {
    id: i64,
    existing: bool,
    wait: Option<String>,
}

async fn make_item(state: &AppState, n: NewItem, verb: &str, data: Option<&Value>) -> ServiceResult<Made> {
    let input = if verb == "todo-for-me" { WaitIn::from_data(data).map_err(ServiceError::BadRequest)? } else { WaitIn::default() };
    let input = WaitIn { not_before: input.not_before.filter(Option::is_some), after_item: input.after_item.filter(Option::is_some) };
    let existing = items::find_open_same(state, &n, verb).await?;
    let wait = if input.is_empty() { None } else { Some(item_wait::check(state, existing.as_ref(), n.topic_id, &input).await?) };
    let made = existing.is_some();
    let id = match existing {
        Some(row) => row.id,
        None => items::create(state, n).await?.id,
    };
    let row = match wait {
        Some(wait) => {
            let row = item_wait::write(state, id, wait).await?;
            items::publish(state, row.clone()).await?;
            Some(row)
        }
        None if verb == "todo-for-me" => items_q::get(&state.pool, id).await?,
        None => None,
    };
    let wait = match row {
        Some(row) => item_wait::describe(state, &row, now_ms()).await?,
        None => None,
    };
    Ok(Made { id, existing: made, wait })
}

pub async fn press(state: &AppState, worker: &WorkerRow, verb: &str, text: &str, data: Option<Value>) -> ServiceResult<Value> {
    let Some(known) = lookup(verb) else {
        let names: Vec<&str> = REGISTRY.iter().map(|v| v.name).collect();
        if verb != "help" {
            bugs::report_with(state, BugKind::ButtonUnknown, Some(verb), &format!("worker {} pressed unknown button {verb}", worker.id), BugContext::default().with("thread_id", worker.thread_id).with("worker_id", worker.id)).await;
        }
        return Err(ServiceError::BadRequest(format!("unknown verb {verb}; the verbs are: {}", names.join(", "))));
    };
    validate(known, text, data.as_ref()).map_err(ServiceError::BadRequest)?;
    if let Some(out) = crate::services::tasks::press_verb(state, worker.thread_id, verb, text, data.as_ref()).await? {
        return Ok(out);
    }
    let choices = pending::normalize_choices(data.as_ref());
    let allow_other = data.as_ref().and_then(|d| d.get("allow_other")).and_then(Value::as_bool).unwrap_or(true);
    let blocking = known.blocking || (verb == "run-script" && data.as_ref().and_then(|d| d.get("blocking")).and_then(Value::as_bool) == Some(true));
    let mut body = json!({"verb": verb, "text": text, "data": data, "blocking": blocking, "choices": choices, "allow_other": allow_other});
    if matches!(verb, "item-done" | "todo-wait") {
        return item_verb(state, worker, verb, text, data.as_ref(), body).await;
    }
    if verb == "propose-sort" {
        let r = crate::services::sort::record_proposal(state, worker.thread_id, text, data.as_ref()).await?;
        return Ok(r);
    }
    if verb == "propose-session-sort" {
        let r = crate::services::sort_sessions::record_group_proposal(state, worker.thread_id, text, data.as_ref()).await?;
        return Ok(r);
    }
    if verb == "question" {
        conversation::append(state, Append { thread_id: worker.thread_id, kind: "button", role: "assistant", body: body.clone(), internal: false, source_uuid: None, ts: None }).await?;
        state.bus.send(StreamMsg::Button { thread_id: worker.thread_id, verb: verb.to_string(), text: text.to_string() });
        let id = pending::open(state, worker.thread_id, Some(worker.id), "question", &body).await?;
        return Ok(json!({"shown": true, "pending_id": id}));
    }
    let mut route_target: Option<(Option<i64>, Option<String>, String)> = None;
    if verb == "propose-route" {
        let thread = topics_q::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
        let source = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
        if source.kind != "chat" {
            return Err(ServiceError::BadRequest("propose-route is for the Chat conversation".into()));
        }
        let d = data.as_ref();
        let topic_id = d.and_then(|d| d.get("topic_id")).and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())));
        let new_topic = d.and_then(|d| d.get("new_topic")).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        route_target = Some(match (topic_id, new_topic) {
            (Some(id), None) => {
                let t = topics_q::get_topic(&state.pool, id).await?.ok_or_else(|| ServiceError::BadRequest("data.topic_id is not a topic".into()))?;
                if t.kind == "chat" || t.state == "archived" {
                    return Err(ServiceError::BadRequest("data.topic_id must be an active topic other than Chat".into()));
                }
                (Some(t.id), None, t.name)
            }
            (None, Some(name)) => {
                let name = crate::services::topics::valid_name(name)?;
                if topics_q::get_topic_by_name(&state.pool, &name).await?.is_some() {
                    return Err(ServiceError::BadRequest(format!("a topic named {name} exists: use its data.topic_id")));
                }
                (None, Some(name.clone()), name)
            }
            _ => return Err(ServiceError::BadRequest("give exactly one of data.topic_id or data.new_topic".into())),
        });
    }
    let kind_target = kind_target_of(state, worker, verb, data.as_ref()).await?;
    let mut item_id = None;
    let mut wait = None;
    if let Some(kind) = known.item {
        let thread = topics_q::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
        let offered: Vec<pending::Choice> = if let Some((id, _, name)) = &route_target {
            let send = if id.is_some() { format!("Send to {name}") } else { format!("Create {name} and send") };
            vec![pending::Choice { id: "send".into(), label: send }, pending::Choice { id: "dismiss".into(), label: "Not now".into() }]
        } else if !choices.is_empty() {
            choices
        } else {
            known.choices.iter().map(|(id, label)| pending::Choice { id: (*id).into(), label: (*label).into() }).collect()
        };
        let d = data.as_ref();
        let str_of = |k: &str| d.and_then(|d| d.get(k)).and_then(Value::as_str).map(str::to_string);
        let n = NewItem {
            kind: kind.into(),
            short: items::short_of(text),
            text: text.to_string(),
            topic_id: Some(thread.topic_id),
            thread_id: Some(worker.thread_id),
            blocking,
            choices_json: (!offered.is_empty()).then(|| serde_json::to_string(&offered).unwrap_or_default()),
            allow_other: allow_other && !(kind == "proposal" || kind == "route" || verb == "approve"),
            cmd: str_of("cmd"),
            name: route_target.as_ref().and_then(|(_, n, _)| n.clone()).or_else(|| kind_target.as_ref().map(|(_, n)| n.clone())).or_else(|| str_of("name")).or_else(|| (kind == "script").then(|| str_of("cmd").map(|c| script_name(&c))).flatten()),
            target_topic_id: route_target.as_ref().and_then(|(id, _, _)| *id).or_else(|| kind_target.as_ref().map(|(id, _)| *id)),
            what: str_of("what").or_else(|| (kind == "script").then(|| text.to_string())),
            sudo: d.and_then(|d| d.get("sudo")).and_then(Value::as_bool).unwrap_or(false),
            body: if kind == "proposal" { Some(json!({"verb": verb, "data": d}).to_string()) } else if kind == "route" { str_of("text") } else { None },
            owner: if verb == "todo-for-me" { Owner::Agent } else { Owner::Person },
            ..Default::default()
        };
        let made = make_item(state, n, verb, data.as_ref()).await?;
        wait = made.wait;
        if made.existing {
            return Ok(answer(verb, json!({"shown": true, "item_id": made.id, "existing": true}), wait));
        }
        item_id = Some(made.id);
        body["item_id"] = json!(item_id);
    }
    announce(state, worker.thread_id, verb, text, body).await?;
    if verb == "done" {
        crate::services::sort::on_done(state, worker.thread_id).await?;
    }
    Ok(answer(verb, json!({"shown": true, "item_id": item_id}), wait))
}

fn answer(verb: &str, mut out: Value, wait: Option<String>) -> Value {
    if verb == "todo-for-me" {
        out["wait"] = json!(wait);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_knows_stage_one_and_two_verbs() {
        for v in ["status", "done", "question", "blocked", "propose-topic", "propose-move", "propose-route", "problem"] {
            assert!(lookup(v).is_some(), "{v}");
        }
        assert!(lookup("nonsense").is_none());
        assert!(lookup("question").unwrap().blocking);
        assert!(!lookup("status").unwrap().blocking);
    }

    #[test]
    fn validation_checks_text_and_required_data() {
        let status = lookup("status").unwrap();
        assert!(validate(status, "ok", None).is_ok());
        assert!(validate(status, "  ", None).is_err());
        assert!(validate(status, &"x".repeat(2001), None).is_err());
        let topic = lookup("propose-topic").unwrap();
        assert!(validate(topic, "new topic", None).is_err());
        assert!(validate(topic, "new topic", Some(&json!({"name": " "}))).is_err());
        assert!(validate(topic, "new topic", Some(&json!({"name": "x"}))).is_ok());
        let kind = lookup("propose-kind").unwrap();
        assert!(validate(kind, "k", Some(&json!({"kind": "weird"}))).is_err());
        assert!(validate(kind, "k", Some(&json!({"kind": "area"}))).is_ok());
        let script = lookup("run-script").unwrap();
        assert!(validate(script, "run it", Some(&json!({"cmd": "rm -rf /"}))).is_err());
        assert!(validate(script, "run it", Some(&json!({"cmd": "/tmp/x.sh"}))).is_ok());
        assert_eq!((script_name("/home/rom/pending/give-back.sh --all"), script_name("/usr/bin/rsync -a x y")), ("give-back.sh".to_string(), "rsync".to_string()));
        assert!(validate(lookup("propose-split").unwrap(), "s", Some(&json!({"parts": []}))).is_err());
    }

    #[test]
    fn registry_covers_the_plan_list() {
        for v in ["propose-topic", "propose-split", "propose-thread", "propose-merge", "propose-kind", "propose-move", "propose-route", "propose-sort", "propose-session-sort", "item-done", "done", "paused", "question", "approve", "run-script", "check-this", "todo-for-you", "todo-for-me", "todo-wait", "review", "status", "blocked", "delivered", "decided", "costly", "problem", "task-add", "task-update"] {
            assert!(lookup(v).is_some(), "{v}");
        }
        assert_eq!(REGISTRY.len(), 28);
    }

    #[test]
    fn task_update_needs_a_numeric_id() {
        let v = lookup("task-update").unwrap();
        assert!(validate(v, "x", None).is_err());
        assert!(validate(v, "x", Some(&json!({"id": "abc"}))).is_err());
        assert!(validate(v, "x", Some(&json!({"id": 3}))).is_ok());
        assert!(validate(lookup("task-add").unwrap(), "write it", None).is_ok());
    }

    #[test]
    fn item_done_needs_text_and_a_numeric_id() {
        let v = lookup("item-done").unwrap();
        assert!(!v.blocking && v.item.is_none());
        assert!(validate(v, "shipped", None).is_err());
        assert!(validate(v, "shipped", Some(&json!({"id": "abc"}))).is_err());
        assert!(validate(v, "shipped", Some(&json!({"id": 4}))).is_ok());
        assert!(validate(v, "shipped", Some(&json!({"id": "4"}))).is_ok());
        assert!(validate(v, " ", Some(&json!({"id": 4}))).is_err());
        assert_eq!(item_id_of(Some(&json!({"id": " 12 "}))), Some(12));
        assert_eq!(item_id_of(Some(&json!({"id": 1.5}))), None);
    }

    #[test]
    fn todo_wait_needs_an_id_and_a_key_and_a_wait_is_typed() {
        let wait = lookup("todo-wait").unwrap();
        assert!(validate(wait, "later", Some(&json!({"id": 3}))).is_err());
        assert!(validate(wait, "later", Some(&json!({"after_item": 2}))).is_err());
        assert!(validate(wait, "later", Some(&json!({"id": 3, "after_item": null}))).is_ok());
        let mine = lookup("todo-for-me").unwrap();
        assert!(validate(mine, "x", None).is_ok());
        assert!(validate(mine, "x", Some(&json!({"after_item": "soon"}))).is_err());
    }

    #[test]
    fn registry_names_are_unique() {
        let mut names: Vec<_> = REGISTRY.iter().map(|v| v.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), REGISTRY.len());
    }
}
