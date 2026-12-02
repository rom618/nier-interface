use crate::AppState;
use crate::error::ServiceResult;
use crate::services::tasks::{self, TaskLine};
use axum::Json;
use axum::extract::{Path, State};

#[utoipa::path(get, path = "/api/threads/{id}/tasks", params(("id" = i64, Path)), responses((status = 200, description = "the agent's checklist since the current worker started, empty when none", body = Vec<TaskLine>), (status = 404)))]
pub async fn list(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Vec<TaskLine>>> {
    Ok(Json(tasks::for_thread(&state, id).await?))
}
