use crate::AppState;
use crate::util::time::now_ms;
use crate::db::warmups::WarmupRow;
use crate::error::ServiceResult;
use crate::services::stats::ThreadAccount;
use crate::services::usage::{StatsView, UsageView};
use crate::services::warming;
use axum::Json;
use axum::extract::{Path, State};

#[utoipa::path(get, path = "/api/usage", responses((status = 200, body = UsageView), (status = 500, description = "the usage source is not reachable")))]
pub async fn usage(State(state): State<AppState>) -> ServiceResult<Json<UsageView>> {
    Ok(Json(state.usage.usage(&state, now_ms()).await?))
}

#[utoipa::path(get, path = "/api/accounts/threads", responses((status = 200, body = Vec<ThreadAccount>), (status = 500, description = "the usage source is not reachable")))]
pub async fn thread_accounts(State(state): State<AppState>) -> ServiceResult<Json<Vec<ThreadAccount>>> {
    Ok(Json(state.usage.thread_accounts(&state, now_ms()).await?))
}

#[utoipa::path(get, path = "/api/stats", responses((status = 200, body = StatsView), (status = 500, description = "the usage source is not reachable")))]
pub async fn stats(State(state): State<AppState>) -> ServiceResult<Json<StatsView>> {
    Ok(Json(state.usage.stats(&state, now_ms()).await?))
}

#[utoipa::path(get, path = "/api/threads/{id}/warmups", params(("id" = i64, Path)), responses((status = 200, body = Vec<WarmupRow>), (status = 404)))]
pub async fn warmups(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Vec<WarmupRow>>> {
    Ok(Json(warming::history(&state, id).await?))
}
