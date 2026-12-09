use crate::AppState;
use crate::db::items::ItemRow;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::sort::{names_close, normalized_name};
use crate::services::topics::{self, TopicKind};
use crate::services::workers;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use utoipa::ToSchema;

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct RouteOut {
    pub topic_id: i64,
    pub thread_id: i64,
    pub event_id: i64,
    pub name: String,
    pub created: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SimilarTopic {
    pub topic_id: i64,
    pub name: String,
}

const STOP_WORDS: &[&str] = &["about", "also", "could", "from", "have", "into", "just", "like", "make", "more", "need", "only", "over", "should", "some", "than", "that", "their", "them", "then", "there", "they", "this", "topic", "what", "when", "will", "with", "would", "your"];

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase).filter(|w| w.chars().count() >= 4 && !STOP_WORDS.contains(&w.as_str())).collect()
}

fn name_parts(name: &str) -> Vec<String> {
    normalized_name(name).split(|c: char| !c.is_alphanumeric()).filter(|p| p.chars().count() >= 3).map(str::to_string).collect()
}

fn score(name: &str, text: &str, topic_name: &str, goal: &str) -> usize {
    if names_close(name, topic_name) {
        return 100;
    }
    let (a, b) = (name_parts(name), name_parts(topic_name));
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    if !short.is_empty() && short.iter().any(|p| p.chars().count() >= 4) && short.iter().all(|p| long.contains(p)) {
        return 50;
    }
    let (wa, wb) = (words(&format!("{name} {text}")), words(&format!("{topic_name} {goal}")));
    let shared = wa.intersection(&wb).count();
    if shared >= 2 && shared * 2 >= wa.len().min(wb.len()) { shared.min(49) } else { 0 }
}

pub fn similar_topic(name: &str, text: &str, topics: &[(i64, String, String)]) -> Option<SimilarTopic> {
    let mut best: Option<(usize, &(i64, String, String))> = None;
    for t in topics {
        let s = score(name, text, &t.1, &t.2);
        if s > 0 && best.is_none_or(|(b, _)| s > b) {
            best = Some((s, t));
        }
    }
    best.map(|(_, t)| SimilarTopic { topic_id: t.0, name: t.1.clone() })
}

pub async fn similar_for(state: &AppState, name: &str, text: &str) -> ServiceResult<Option<SimilarTopic>> {
    let topics: Vec<(i64, String, String)> = tq::list_topics(&state.pool)
        .await?
        .into_iter()
        .filter(|t| t.state == "active" && t.kind != TopicKind::Chat.as_str() && !t.name.starts_with("sort-"))
        .map(|t| (t.id, t.name, t.goal.unwrap_or_default()))
        .collect();
    Ok(similar_topic(name, text, &topics))
}

pub async fn send(state: &AppState, item: &ItemRow, to: Option<i64>, edited: Option<&str>) -> ServiceResult<RouteOut> {
    let text = match edited {
        Some(t) => t.trim(),
        None => item.body.as_deref().map(str::trim).unwrap_or(""),
    };
    if text.is_empty() {
        return Err(ServiceError::BadRequest("the route card has no message".into()));
    }
    let (topic, created) = match (to.or(item.target_topic_id), item.name.as_deref()) {
        (Some(id), _) => {
            let t = tq::get_topic(&state.pool, id).await?.ok_or_else(|| ServiceError::Conflict("that topic is gone".into()))?;
            if t.state == "archived" {
                return Err(ServiceError::Conflict(format!("{} is archived", t.name)));
            }
            if t.kind == TopicKind::Chat.as_str() {
                return Err(ServiceError::BadRequest("a route card goes to a topic other than Chat".into()));
            }
            (t, false)
        }
        (None, Some(name)) => (topics::create(state, name, TopicKind::Task, None).await?.topic, true),
        (None, None) => return Err(ServiceError::BadRequest("the route card has no target".into())),
    };
    let threads = tq::threads_of_topic(&state.pool, topic.id).await?;
    let thread = threads.iter().find(|t| t.state == "active" && !t.archived).or(threads.first()).ok_or(ServiceError::NotFound)?;
    let event = workers::send_from_app(state, thread.id, text).await?;
    Ok(RouteOut { topic_id: topic.id, thread_id: thread.id, event_id: event.id, name: topic.name, created })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topics() -> Vec<(i64, String, String)> {
        vec![
            (1, "aether-jekyll".into(), "static site of aether".into()),
            (2, "ciel".into(), String::new()),
            (3, "homeserver".into(), "backup timer and nightly restic runs on the server".into()),
            (4, "dotfiles".into(), String::new()),
        ]
    }

    #[test]
    fn a_near_name_is_similar() {
        assert_eq!(similar_topic("aether-jekyl", "", &topics()).map(|s| s.topic_id), Some(1));
        assert_eq!(similar_topic("Ciel_2", "", &topics()).map(|s| s.topic_id), Some(2));
    }

    #[test]
    fn a_name_holding_a_whole_topic_name_is_similar() {
        assert_eq!(similar_topic("ciel-wifi", "", &topics()).map(|s| s.name), Some("ciel".to_string()));
    }

    #[test]
    fn shared_words_with_the_goal_are_similar() {
        assert_eq!(similar_topic("restic-fix", "the nightly backup fails", &topics()).map(|s| s.topic_id), Some(3));
    }

    #[test]
    fn unrelated_names_and_short_words_are_not() {
        assert_eq!(similar_topic("garden", "plant the tomatoes this week", &topics()), None);
        assert_eq!(similar_topic("cie", "", &topics()), None);
        assert_eq!(similar_topic("notes", "the and of", &[(9, "notes-old".into(), String::new())]).map(|s| s.topic_id), Some(9));
    }

    #[test]
    fn the_closest_wins() {
        let list = vec![(1, "backup".into(), "nightly restic runs".into()), (2, "backups".into(), String::new())];
        assert_eq!(similar_topic("backups", "nightly restic", &list).map(|s| s.topic_id), Some(2));
    }
}
