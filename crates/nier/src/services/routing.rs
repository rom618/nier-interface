use crate::AppState;
use crate::db::items::ItemRow;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::topics::{self, TopicKind};
use crate::services::workers;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct RouteOut {
    pub topic_id: i64,
    pub thread_id: i64,
    pub event_id: i64,
    pub name: String,
    pub created: bool,
}

pub async fn send(state: &AppState, item: &ItemRow) -> ServiceResult<RouteOut> {
    let text = item.body.as_deref().map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| ServiceError::BadRequest("the route card has no message".into()))?;
    let (topic, created) = match (item.target_topic_id, item.name.as_deref()) {
        (Some(id), _) => {
            let t = tq::get_topic(&state.pool, id).await?.ok_or_else(|| ServiceError::Conflict("that topic is gone".into()))?;
            if t.state == "archived" {
                return Err(ServiceError::Conflict(format!("{} is archived", t.name)));
            }
            (t, false)
        }
        (None, Some(name)) => (topics::create(state, name, TopicKind::Task, None).await?.topic, true),
        (None, None) => return Err(ServiceError::BadRequest("the route card has no target".into())),
    };
    let threads = tq::threads_of_topic(&state.pool, topic.id).await?;
    let thread = threads.iter().find(|t| t.state == "active").or(threads.first()).ok_or(ServiceError::NotFound)?;
    let event = workers::send_message(state, thread.id, text).await?;
    Ok(RouteOut { topic_id: topic.id, thread_id: thread.id, event_id: event.id, name: topic.name, created })
}
