use crate::AppState;
use crate::db::sort::RunRow;
use crate::error::ServiceResult;
use crate::services::sort::{self, Edits, ProposalView};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use utoipa::IntoParams;

#[derive(Deserialize, IntoParams)]
pub struct ProposalQuery {
    pub state: Option<String>,
}

#[utoipa::path(post, path = "/api/sort/propose", responses((status = 200, body = RunRow), (status = 409, description = "a run is still running")))]
pub async fn propose(State(state): State<AppState>) -> ServiceResult<Json<RunRow>> {
    Ok(Json(sort::propose(&state).await?))
}

#[utoipa::path(post, path = "/api/sort/weekly", responses((status = 200, body = sort::WeeklyReport), (status = 409, description = "a worker run is still running")))]
pub async fn weekly(State(state): State<AppState>) -> ServiceResult<Json<sort::WeeklyReport>> {
    Ok(Json(sort::weekly(&state, crate::db::now_ms()).await?))
}

#[utoipa::path(get, path = "/api/sort/runs", responses((status = 200, body = Vec<RunRow>)))]
pub async fn runs(State(state): State<AppState>) -> ServiceResult<Json<Vec<RunRow>>> {
    Ok(Json(sort::runs(&state).await?))
}

#[utoipa::path(get, path = "/api/sort/proposals", params(ProposalQuery), responses((status = 200, body = Vec<ProposalView>)))]
pub async fn list(State(state): State<AppState>, Query(q): Query<ProposalQuery>) -> ServiceResult<Json<Vec<ProposalView>>> {
    Ok(Json(sort::list(&state, q.state.as_deref()).await?))
}

#[utoipa::path(post, path = "/api/sort/proposals/{id}/accept", params(("id" = i64, Path)), request_body = Edits, responses((status = 200, body = ProposalView), (status = 400), (status = 404), (status = 409)))]
pub async fn accept(State(state): State<AppState>, Path(id): Path<i64>, body: Option<Json<Edits>>) -> ServiceResult<Json<ProposalView>> {
    Ok(Json(sort::accept(&state, id, body.map(|b| b.0).unwrap_or_default()).await?))
}

#[utoipa::path(post, path = "/api/sort/proposals/{id}/refuse", params(("id" = i64, Path)), responses((status = 200, body = ProposalView), (status = 404), (status = 409)))]
pub async fn refuse(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ProposalView>> {
    Ok(Json(sort::refuse(&state, id).await?))
}
