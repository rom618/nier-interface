use crate::AppState;
use crate::db::now_ms;
use crate::db::warmups::WarmupRow;
use crate::error::ServiceResult;
use crate::services::stats::{self, StatsAccount, ThreadAccount, UsageAccount};
use crate::services::warming;
use axum::Json;
use axum::extract::{Path, State};

#[utoipa::path(get, path = "/api/usage", responses((status = 200, body = Vec<UsageAccount>), (status = 500, description = "aether not reachable")))]
pub async fn usage(State(state): State<AppState>) -> ServiceResult<Json<Vec<UsageAccount>>> {
    Ok(Json(stats::usage(&state, now_ms() as f64).await?))
}

#[utoipa::path(get, path = "/api/accounts/threads", responses((status = 200, body = Vec<ThreadAccount>), (status = 500, description = "aether not reachable")))]
pub async fn thread_accounts(State(state): State<AppState>) -> ServiceResult<Json<Vec<ThreadAccount>>> {
    Ok(Json(stats::thread_accounts(&state, now_ms()).await?))
}

#[utoipa::path(get, path = "/api/stats", responses((status = 200, body = Vec<StatsAccount>), (status = 500, description = "aether not reachable")))]
pub async fn stats(State(state): State<AppState>) -> ServiceResult<Json<Vec<StatsAccount>>> {
    Ok(Json(stats::stats(&state, now_ms() as f64).await?))
}

#[utoipa::path(get, path = "/api/threads/{id}/warmups", params(("id" = i64, Path)), responses((status = 200, body = Vec<WarmupRow>), (status = 404)))]
pub async fn warmups(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Vec<WarmupRow>>> {
    Ok(Json(warming::history(&state, id).await?))
}
