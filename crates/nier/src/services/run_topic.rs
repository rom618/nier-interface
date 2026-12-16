use crate::AppState;
use crate::db::sort as q;

pub async fn is_run_topic(state: &AppState, topic_id: i64) -> bool {
    matches!(q::run_of_topic(&state.pool, topic_id).await, Ok(Some(_)))
}
