use crate::AppState;
use crate::error::ServiceResult;
use crate::services::perm_rules::{self, PermissionsView, RemovedOut};
use axum::Json;
use axum::extract::{Path, State};

#[utoipa::path(get, path = "/api/topics/{id}/permissions", params(("id" = i64, Path)), responses((status = 200, body = PermissionsView, description = "the permission mode and the rules saved by Allow always"), (status = 404)))]
pub async fn get(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<PermissionsView>> {
    Ok(Json(perm_rules::view(&state, id).await?))
}

#[utoipa::path(delete, path = "/api/topics/{id}/permissions/{rule_id}", params(("id" = i64, Path), ("rule_id" = i64, Path)), responses((status = 200, body = RemovedOut, description = "applies is now (idle or no worker), after_turn, or next_start when a worker could not write its summary and keeps running; a running worker restarts to forget the rule"), (status = 404)))]
pub async fn remove(State(state): State<AppState>, Path((id, rule_id)): Path<(i64, i64)>) -> ServiceResult<Json<RemovedOut>> {
    Ok(Json(perm_rules::remove(&state, id, rule_id).await?))
}
