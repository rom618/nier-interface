use crate::AppState;
use crate::error::ServiceResult;

pub async fn blocking_open(_state: &AppState, _thread_id: i64) -> ServiceResult<bool> {
    Ok(false)
}
