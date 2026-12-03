use crate::AppState;
use crate::db::items::ItemRow;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::agent;
use crate::services::topic_change::{self, Change};
use crate::services::topics::{self, InfoPatch, TopicKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

const ACTOR: &str = "rom";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ApplyOut {
    pub summary: String,
    pub name: Option<String>,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub created: bool,
    pub created_ids: Vec<i64>,
    pub applied_id: Option<i64>,
}

fn parsed(item: &ItemRow) -> Option<(String, Value)> {
    let body: Value = serde_json::from_str(item.body.as_deref()?).ok()?;
    let verb = body.get("verb")?.as_str()?.to_string();
    Some((verb, body.get("data").cloned().unwrap_or(Value::Null)))
}

pub fn applies(item: &ItemRow) -> bool {
    item.kind == "proposal" && parsed(item).is_some()
}

fn text<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn reference(data: &Value, key: &str) -> ServiceResult<String> {
    match data.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_string()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => Err(ServiceError::BadRequest(format!("the proposal has no {key}"))),
    }
}

fn kind_of(data: &Value) -> ServiceResult<TopicKind> {
    match text(data, "kind") {
        None | Some("task") => Ok(TopicKind::Task),
        Some("area") => Ok(TopicKind::Area),
        Some(other) => Err(ServiceError::BadRequest(format!("a proposed topic kind must be area or task, not {other}"))),
    }
}

struct Part {
    name: String,
    goal: Option<String>,
}

fn parts_of(data: &Value) -> ServiceResult<Vec<Part>> {
    let list = data.get("parts").and_then(Value::as_array).ok_or_else(|| ServiceError::BadRequest("the proposal has no parts".into()))?;
    let mut out = Vec::new();
    for p in list {
        let (name, goal) = match p {
            Value::String(s) => (s.clone(), None),
            Value::Object(_) => (text(p, "name").unwrap_or("").to_string(), text(p, "goal").map(str::to_string)),
            _ => (String::new(), None),
        };
        out.push(Part { name: topics::valid_name(&name)?, goal });
    }
    if out.is_empty() {
        return Err(ServiceError::BadRequest("the proposal has no parts".into()));
    }
    Ok(out)
}

async fn name_free(state: &AppState, name: &str) -> ServiceResult<()> {
    if tq::get_topic_by_name(&state.pool, name).await?.is_some() {
        return Err(ServiceError::Conflict(format!("a topic named {name} exists")));
    }
    Ok(())
}

async fn make_topic(state: &AppState, name: &str, kind: TopicKind, goal: Option<&str>) -> ServiceResult<(i64, i64)> {
    let view = topics::create(state, name, kind, None).await?;
    let (topic_id, thread_id) = (view.topic.id, view.threads.first().map(|t| t.thread.id).unwrap_or(0));
    if let Some(goal) = goal {
        topics::set_info(state, topic_id, InfoPatch { goal: Some(goal.to_string()), ..Default::default() }).await?;
    }
    Ok((topic_id, thread_id))
}

pub fn slot_of(item: &ItemRow) -> Option<i64> {
    let (verb, data) = parsed(item)?;
    if !matches!(verb.as_str(), "propose-topic" | "propose-move" | "propose-merge" | "propose-split") {
        return None;
    }
    data.get("slot").and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
}

pub async fn apply(state: &AppState, item: &ItemRow, dry_run: bool) -> ServiceResult<ApplyOut> {
    let (verb, data) = parsed(item).ok_or_else(|| ServiceError::BadRequest("this proposal carries nothing Nier can apply".into()))?;
    let source = match item.topic_id {
        Some(t) => tq::get_topic(&state.pool, t).await?.ok_or(ServiceError::NotFound)?,
        None => return Err(ServiceError::BadRequest("the proposal has no topic".into())),
    };
    match verb.as_str() {
        "propose-topic" => {
            let name = topics::valid_name(text(&data, "name").unwrap_or(""))?;
            let kind = kind_of(&data)?;
            name_free(state, &name).await?;
            if dry_run {
                return Ok(ApplyOut { summary: format!("creates the {} topic {name}", kind.as_str()), name: Some(name), ..Default::default() });
            }
            let (topic_id, thread_id) = make_topic(state, &name, kind, text(&data, "goal")).await?;
            Ok(ApplyOut { summary: format!("created the topic {name}"), name: Some(name), topic_id: Some(topic_id), thread_id: Some(thread_id), created: true, created_ids: vec![topic_id], applied_id: None })
        }
        "propose-split" => {
            let parts = parts_of(&data)?;
            for p in &parts {
                name_free(state, &p.name).await?;
            }
            let names = parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
            if dry_run {
                return Ok(ApplyOut { summary: format!("creates {} topics: {names}", parts.len()), name: Some(parts[0].name.clone()), ..Default::default() });
            }
            let mut created = Vec::new();
            let mut first_thread = None;
            for p in &parts {
                let (topic_id, thread_id) = make_topic(state, &p.name, TopicKind::Task, p.goal.as_deref()).await?;
                created.push(topic_id);
                first_thread.get_or_insert(thread_id);
            }
            Ok(ApplyOut { summary: format!("created the topics {names}"), name: Some(parts[0].name.clone()), topic_id: created.first().copied(), thread_id: first_thread, created: true, created_ids: created, applied_id: None })
        }
        "propose-thread" => {
            let title = topics::valid_name(text(&data, "title").unwrap_or(""))?;
            if tq::threads_of_topic(&state.pool, source.id).await?.iter().any(|t| t.title == title) {
                return Err(ServiceError::Conflict(format!("{} already has a thread {title}", source.name)));
            }
            let makes_area = source.kind == TopicKind::Task.as_str();
            if dry_run {
                let lead = if makes_area { format!("makes {} an area and ", source.name) } else { String::new() };
                return Ok(ApplyOut { summary: format!("{lead}adds the thread {title} to {}", source.name), name: Some(title), topic_id: Some(source.id), ..Default::default() });
            }
            let mut applied_id = None;
            if makes_area {
                applied_id = topic_change::apply(state, source.id, Change::Kind("area".into()), ACTOR, None, false).await?.id;
            }
            let view = topics::create(state, &title, TopicKind::Area, Some(source.id)).await?;
            let thread_id = view.threads.iter().find(|t| t.thread.title == title).map(|t| t.thread.id);
            Ok(ApplyOut { summary: format!("created the thread {title}"), name: Some(title), topic_id: Some(source.id), thread_id, created: true, created_ids: thread_id.into_iter().collect(), applied_id })
        }
        "propose-merge" => {
            let into = agent::resolve_topic(state, &reference(&data, "into")?).await?;
            let out = topic_change::apply(state, source.id, Change::MergeInto(into.id), ACTOR, None, dry_run).await?;
            Ok(ApplyOut { summary: if dry_run { format!("merges {} into {}", source.name, into.name) } else { format!("merged {} into {}", source.name, into.name) }, name: Some(into.name), topic_id: Some(into.id), applied_id: out.id, ..Default::default() })
        }
        "propose-kind" => {
            let kind = text(&data, "kind").unwrap_or("").to_string();
            let out = topic_change::apply(state, source.id, Change::Kind(kind.clone()), ACTOR, None, dry_run).await?;
            let summary = if dry_run { format!("sets the kind of {} to {kind}", source.name) } else { format!("set the kind of {} to {kind}", source.name) };
            Ok(ApplyOut { summary, name: Some(source.name.clone()), topic_id: Some(source.id), applied_id: out.id, ..Default::default() })
        }
        "propose-move" => {
            let thread_id = item.thread_id.ok_or_else(|| ServiceError::BadRequest("the proposal has no thread to move".into()))?;
            let to = agent::resolve_topic(state, &reference(&data, "to")?).await?;
            let out = topic_change::apply(state, source.id, Change::MoveThread { thread_id, to_topic: to.id }, ACTOR, None, dry_run).await?;
            Ok(ApplyOut { summary: if dry_run { format!("moves this thread to {}", to.name) } else { format!("moved this thread to {}", to.name) }, name: Some(to.name), topic_id: Some(to.id), thread_id: Some(thread_id), applied_id: out.id, ..Default::default() })
        }
        other => Err(ServiceError::BadRequest(format!("{other} is not a proposal Nier can apply"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_split_part_is_a_name_or_an_object() {
        let parts = parts_of(&json!({"parts": ["alpha", {"name": "beta", "goal": "second"}]})).unwrap();
        assert_eq!((parts[0].name.as_str(), parts[0].goal.clone()), ("alpha", None));
        assert_eq!((parts[1].name.as_str(), parts[1].goal.as_deref()), ("beta", Some("second")));
        assert!(parts_of(&json!({"parts": []})).is_err());
        assert!(parts_of(&json!({"parts": [{"goal": "x"}]})).is_err());
        assert!(parts_of(&json!({})).is_err());
    }

    #[test]
    fn a_proposed_kind_is_area_or_task() {
        assert_eq!(kind_of(&json!({})).unwrap(), TopicKind::Task);
        assert_eq!(kind_of(&json!({"kind": "area"})).unwrap(), TopicKind::Area);
        assert!(kind_of(&json!({"kind": "general"})).is_err());
    }

    #[test]
    fn a_reference_is_a_name_or_an_id() {
        assert_eq!(reference(&json!({"into": " dots "}), "into").unwrap(), "dots");
        assert_eq!(reference(&json!({"into": 12}), "into").unwrap(), "12");
        assert!(reference(&json!({}), "into").is_err());
    }
}
