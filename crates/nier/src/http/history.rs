use crate::AppState;
use crate::error::ServiceResult;
use crate::services::conversation::EventView;
use crate::services::transcripts::{self, HistoryEntry, ScanIn, ScanReport};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use utoipa::IntoParams;

#[derive(Deserialize, IntoParams)]
pub struct TranscriptEventsQuery {
    pub after: Option<i64>,
    pub limit: Option<i64>,
}

#[utoipa::path(get, path = "/api/threads/{id}/history", params(("id" = i64, Path)), responses((status = 200, body = Vec<HistoryEntry>), (status = 404)))]
pub async fn history(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Vec<HistoryEntry>>> {
    Ok(Json(transcripts::history(&state, id).await?))
}

#[utoipa::path(get, path = "/api/transcripts/{id}/events", params(("id" = i64, Path), TranscriptEventsQuery), responses((status = 200, body = Vec<EventView>), (status = 404)))]
pub async fn events(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<TranscriptEventsQuery>) -> ServiceResult<Json<Vec<EventView>>> {
    Ok(Json(transcripts::events(&state, id, q.after, q.limit).await?))
}

#[utoipa::path(post, path = "/api/transcripts/scan", request_body(content = ScanIn, description = "optional, dry_run defaults to true"), responses((status = 200, body = ScanReport), (status = 409, description = "private paths file missing")))]
pub async fn scan(State(state): State<AppState>, body: Option<Json<ScanIn>>) -> ServiceResult<Json<ScanReport>> {
    let dry_run = body.map(|b| b.0.dry_run).unwrap_or(true);
    Ok(Json(transcripts::scan(&state, dry_run).await?))
}
