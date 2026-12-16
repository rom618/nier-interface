use crate::AppState;
use crate::error::ServiceResult;
use crate::services::culled_cleanup::{self, CulledReport};
use crate::services::large_files::{self, LargeReport};
use crate::services::retention::{self, RetentionReport};
use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct RetentionIn {
    pub dry_run: Option<bool>,
}

#[utoipa::path(post, path = "/api/upkeep/retention", request_body = RetentionIn, responses((status = 200, body = RetentionReport)))]
pub async fn retention(State(state): State<AppState>, body: Option<Json<RetentionIn>>) -> ServiceResult<Json<RetentionReport>> {
    let dry_run = body.and_then(|b| b.0.dry_run).unwrap_or(true);
    Ok(Json(retention::run(&state, dry_run, crate::util::time::now_ms()).await?))
}

#[utoipa::path(post, path = "/api/upkeep/large", request_body = RetentionIn, responses((status = 200, body = LargeReport)))]
pub async fn large(State(state): State<AppState>, body: Option<Json<RetentionIn>>) -> ServiceResult<Json<LargeReport>> {
    let dry_run = body.and_then(|b| b.0.dry_run).unwrap_or(true);
    Ok(Json(large_files::run(&state, dry_run).await?))
}

#[utoipa::path(post, path = "/api/upkeep/culled", request_body = RetentionIn, responses((status = 200, body = CulledReport)))]
pub async fn culled(State(state): State<AppState>, body: Option<Json<RetentionIn>>) -> ServiceResult<Json<CulledReport>> {
    let dry_run = body.and_then(|b| b.0.dry_run).unwrap_or(true);
    Ok(Json(culled_cleanup::run(&state, dry_run, crate::util::time::now_ms()).await?))
}
