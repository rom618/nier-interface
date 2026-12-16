use crate::AppState;
use crate::db::items::ItemRow;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::topics::{self, TopicKind};
use serde::Serialize;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct RouteOut {
    pub topic_id: i64,
    pub thread_id: i64,
    pub event_id: i64,
    pub name: String,
    pub created: bool,
}

pub use crate::services::model::item::SimilarTopic;

pub use crate::services::topic_match::{similar_for, similar_topic};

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
    let event = state.send_from_app(thread.id, text).await?;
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
