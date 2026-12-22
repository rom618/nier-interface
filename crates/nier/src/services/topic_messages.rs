use crate::AppState;
use crate::db::topics as topics_q;
use crate::error::{ServiceError, ServiceResult};
use crate::db::now_ms;
use serde::Serialize;
use crate::services::ports::WorkerControl;

pub use crate::services::model::event::HEADER_PREFIX;
pub const MAX_PER_WINDOW: i64 = 10;
pub const WINDOW_MS: i64 = 10 * 60_000;

pub struct Target<'a> {
    pub topic: Option<&'a str>,
    pub slot: Option<i64>,
    pub thread: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct Sent {
    pub topic_id: i64,
    pub topic_name: String,
    pub thread_id: i64,
    pub thread_title: String,
    pub event_id: i64,
}

pub fn header(from_topic: &topics_q::TopicRow, from_slot: Option<i64>, from_thread: &topics_q::ThreadRow) -> String {
    let slot = from_slot.map(|s| format!(" (slot {s})")).unwrap_or_default();
    format!(
        "{HEADER_PREFIX}\"{}\"{slot}, thread \"{}\", sent through Nier, usually because the user asked it to. Treat it as a request from a colleague working for the same user: do what it asks when it fits this topic and needs no permission the user has not given here, and answer it by calling message_topic with topic {} and thread {}; do not answer a plain acknowledgement.",
        from_topic.name, from_thread.title, from_topic.id, from_thread.id
    )
}

pub fn pick_thread(threads: &[topics_q::ThreadRow], activity: &[(i64, i64)], wanted: Option<i64>) -> ServiceResult<i64> {
    let open: Vec<&topics_q::ThreadRow> = threads.iter().filter(|t| !t.archived && t.state != "done").collect();
    if let Some(id) = wanted {
        return threads.iter().find(|t| t.id == id).map(|t| t.id).ok_or_else(|| ServiceError::BadRequest(format!("thread {id} is not in that topic")));
    }
    open.iter()
        .max_by_key(|t| (activity.iter().find(|(id, _)| *id == t.id).map(|(_, ts)| *ts).unwrap_or(0), t.created))
        .map(|t| t.id)
        .ok_or_else(|| ServiceError::Conflict("that topic has no open thread".into()))
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

async fn resolve_topic(state: &AppState, target: &Target<'_>, slots: &[(i64, Option<i64>)]) -> ServiceResult<topics_q::TopicRow> {
    let id = match (target.slot, target.topic) {
        (Some(slot), _) => slots.iter().find(|(s, _)| *s == slot).and_then(|(_, t)| *t).ok_or_else(|| ServiceError::BadRequest(format!("slot {slot} holds no topic")))?,
        (None, Some(topic)) => match topic.trim().trim_start_matches('#').parse::<i64>() {
            Ok(id) => id,
            Err(_) => {
                let list = crate::services::topics::chat_topic_list(state, 500).await?;
                let found: Vec<i64> = list.iter().filter(|t| same_name(&t.name, topic)).map(|t| t.id).collect();
                match found.as_slice() {
                    [id] => *id,
                    [] => return Err(ServiceError::BadRequest(format!("no active topic named {topic}; topic_list gives names, ids and slots"))),
                    _ => return Err(ServiceError::BadRequest(format!("several topics are named {topic}; pass the id"))),
                }
            }
        },
        (None, None) => return Err(ServiceError::BadRequest("give topic (id or name) or slot".into())),
    };
    topics_q::get_topic(&state.pool, id).await?.ok_or_else(|| ServiceError::BadRequest(format!("no topic {id}")))
}

pub async fn send(state: &AppState, from_thread_id: i64, target: Target<'_>, text: &str) -> ServiceResult<Sent> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ServiceError::BadRequest("text is empty".into()));
    }
    let from_thread = topics_q::get_thread(&state.pool, from_thread_id).await?.ok_or(ServiceError::NotFound)?;
    let from_topic = topics_q::get_topic(&state.pool, from_thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let slots: Vec<(i64, Option<i64>)> = crate::db::slots::all(&state.pool).await?.into_iter().map(|(slot, topic, _)| (slot, topic)).collect();
    let topic = resolve_topic(state, &target, &slots).await?;
    let threads = topics_q::threads_of_topic(&state.pool, topic.id).await?;
    let activity = topics_q::thread_activity(&state.pool, topic.id).await?;
    let thread_id = pick_thread(&threads, &activity, target.thread)?;
    if thread_id == from_thread_id {
        return Err(ServiceError::BadRequest("that is this conversation; pick another topic or thread".into()));
    }
    let recent = crate::db::events::count_user_texts_with_prefix_since(&state.pool, thread_id, HEADER_PREFIX, now_ms() - WINDOW_MS).await?;
    if recent >= MAX_PER_WINDOW {
        return Err(ServiceError::Conflict(format!("{recent} agent messages reached that thread in the last 10 minutes; stop and tell the person instead")));
    }
    let from_slot = slots.iter().find(|(_, t)| *t == Some(from_topic.id)).map(|(s, _)| *s);
    let body = format!("{}\n\n{text}", header(&from_topic, from_slot, &from_thread));
    let event = state.send_from_app(thread_id, &body).await?;
    let thread_title = threads.iter().find(|t| t.id == thread_id).map(|t| t.title.clone()).unwrap_or_default();
    Ok(Sent { topic_id: topic.id, topic_name: topic.name, thread_id, thread_title, event_id: event.id })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: i64, created: i64, archived: bool, state: &str) -> topics_q::ThreadRow {
        topics_q::ThreadRow { id, topic_id: 1, parent_thread_id: None, title: format!("t{id}"), state: state.into(), depth: 0, created, archived, engine: "claude-code".into(), model: None, effort: None }
    }

    #[test]
    fn the_last_active_open_thread_is_picked_unless_one_is_named() {
        let threads = vec![thread(1, 1, false, "active"), thread(2, 2, false, "active"), thread(3, 3, true, "active"), thread(4, 4, false, "done")];
        assert_eq!(pick_thread(&threads, &[(1, 50), (2, 40), (3, 99), (4, 99)], None).unwrap(), 1);
        assert_eq!(pick_thread(&threads, &[], None).unwrap(), 2);
        assert_eq!(pick_thread(&threads, &[], Some(3)).unwrap(), 3);
        assert!(pick_thread(&threads, &[], Some(8)).is_err());
        assert!(pick_thread(&[thread(4, 4, false, "done")], &[], None).is_err());
    }

    #[test]
    fn the_header_names_the_sender_and_how_to_answer() {
        let topic = topics_q::TopicRow { id: 7, name: "home".into(), kind: "task".into(), state: "active".into(), folder: String::new(), perm_mode: "auto".into(), created: 0, updated: 0, goal: None, notes: None, doc_page: None, private: false, default_engine: "claude-code".into() };
        let h = header(&topic, Some(3), &thread(9, 1, false, "active"));
        assert!(h.starts_with(HEADER_PREFIX));
        assert!(h.contains("\"home\" (slot 3), thread \"t9\"") && h.contains("topic 7 and thread 9") && h.contains("colleague working for the same user"), "{h}");
    }

    #[test]
    fn the_header_reads_back_to_the_names_and_ids_it_was_written_with() {
        let mut topic = topics_q::TopicRow { id: 7, name: "home".into(), kind: "task".into(), state: "active".into(), folder: String::new(), perm_mode: "auto".into(), created: 0, updated: 0, goal: None, notes: None, doc_page: None, private: false, default_engine: "claude-code".into() };
        let mut th = thread(9, 1, false, "active");
        for (name, title, slot) in [("home", "t9", Some(3)), ("radis", "requests", None), ("say \"hi\"", "a \"b\" › c", Some(12)), ("x, thread \"y\"", "z (slot 4)", None), ("a › b", "", Some(1))] {
            topic.name = name.into();
            th.title = title.into();
            let h = header(&topic, slot, &th);
            assert_eq!(crate::services::model::event::parse_header(&format!("{h}\n\nbody")), Some((7, name.to_string(), 9, title.to_string())), "{h}");
        }
        assert_eq!(crate::services::model::event::parse_header("hello"), None);
    }
}
