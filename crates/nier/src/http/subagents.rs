use crate::AppState;
use crate::engine::claude_code::subagents::Step;
use crate::error::ServiceResult;
use crate::services::subagents::{self, SubAgentView};
use axum::Json;
use axum::extract::{Path, State};

#[utoipa::path(get, path = "/api/threads/{id}/subagents", params(("id" = i64, Path)), responses((status = 200, body = Vec<SubAgentView>), (status = 404)))]
pub async fn list(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Vec<SubAgentView>>> {
    Ok(Json(subagents::list(&state, id).await?))
}

#[utoipa::path(get, path = "/api/subagents/{id}/transcript", params(("id" = String, Path)), responses((status = 200, body = Vec<Step>), (status = 404)))]
pub async fn transcript(State(state): State<AppState>, Path(id): Path<String>) -> ServiceResult<Json<Vec<Step>>> {
    Ok(Json(subagents::transcript(&state, &id).await?))
}
