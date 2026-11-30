use crate::AppState;
use crate::error::ServiceResult;
use crate::services::live::{self, WorkerSnapshot};
use axum::Json;
use axum::extract::State;
use std::collections::BTreeMap;

#[utoipa::path(get, path = "/api/workers", responses((status = 200, description = "map of thread id to {state, turn}; threads without a running worker are absent (cold)", body = BTreeMap<i64, WorkerSnapshot>)))]
pub async fn snapshot(State(state): State<AppState>) -> ServiceResult<Json<BTreeMap<i64, WorkerSnapshot>>> {
    Ok(Json(live::snapshot(&state).await?))
}
