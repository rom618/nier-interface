use super::{FileMove, quiesce, revert_moves, trash_tmp};
use crate::AppState;
use crate::db::{now_ms, topics as q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::ports::WorkerControl;
use crate::services::topics::{self, TopicView};

pub async fn set_topic_archived(state: &AppState, topic_id: i64, archived: bool) -> ServiceResult<TopicView> {
    change_archived(state, topic_id, archived).await?;
    state.bus.send(crate::services::stream::StreamMsg::Topics);
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    topics::view(state, topic).await
}

pub async fn archive(state: &AppState, topic_id: i64) -> ServiceResult<TopicView> {
    quiesce(state, topic_id).await?;
    set_topic_archived(state, topic_id, true).await
}

pub async fn change_archived(state: &AppState, topic_id: i64, archived: bool) -> ServiceResult<Vec<FileMove>> {
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let target = if archived { "archived" } else { "active" };
    if topic.state == target {
        return Ok(Vec::new());
    }
    if !archived {
        q::set_topic_state(&state.pool, topic_id, target, now_ms()).await?;
        crate::services::model::laposte::topics_changed(state);
        return Ok(Vec::new());
    }
    let trashed = trash_tmp(&crate::services::topic_files::scratch_dir(&state.config, topic.id), now_ms())?;
    if let Err(e) = q::set_topic_state(&state.pool, topic_id, target, now_ms()).await {
        revert_moves(&trashed);
        return Err(e.into());
    }
    crate::services::slots::release(state, topic_id).await?;
    for t in q::threads_of_topic(&state.pool, topic_id).await? {
        state.retire_thread(t.id).await;
    }
    crate::services::model::laposte::topics_changed(state);
    Ok(trashed)
}
