use super::{Change, ChangeOut, apply};
use crate::AppState;
use crate::db::topics as q;
use crate::error::{ServiceError, ServiceResult};

pub async fn move_thread(state: &AppState, thread_id: i64, to_topic: i64, actor: &str, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    apply(state, thread.topic_id, Change::MoveThread { thread_id, to_topic }, actor, None, dry_run).await
}

pub async fn rename_thread(state: &AppState, thread_id: i64, title: &str, actor: &str, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    apply(state, thread.topic_id, Change::RenameThread { thread_id, title: title.to_string() }, actor, None, dry_run).await
}

pub async fn archive_thread(state: &AppState, thread_id: i64, archived: bool, actor: &str, dry_run: bool) -> ServiceResult<ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    apply(state, thread.topic_id, Change::ArchiveThread { thread_id, archived }, actor, None, dry_run).await
}
