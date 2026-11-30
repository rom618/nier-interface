use crate::AppState;
use crate::error::ServiceResult;
use crate::services::activity::{self, ActivityView};
use axum::Json;
use axum::extract::{Path, State};

#[utoipa::path(get, path = "/api/threads/{id}/activity", params(("id" = i64, Path)), responses((status = 200, description = "the live turn, or null when the agent is idle", body = Option<ActivityView>), (status = 404)))]
pub async fn get(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Option<ActivityView>>> {
    Ok(Json(activity::get(&state, id).await?))
}
