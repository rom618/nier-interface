use crate::AppState;
use crate::db::sort::RunRow;
use crate::error::ServiceResult;
use crate::services::sort::{self, Edits, ProposalView};
use crate::services::topic_change::{self, AppliedView, UndoOut};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use super::agent::yes;
use utoipa::IntoParams;

#[derive(Deserialize, IntoParams)]
pub struct ProposalQuery {
    pub state: Option<String>,
}

#[utoipa::path(post, path = "/api/sort/propose", responses((status = 200, body = RunRow), (status = 409, description = "a run is still running")))]
pub async fn propose(State(state): State<AppState>) -> ServiceResult<Json<RunRow>> {
    Ok(Json(sort::propose(&state).await?))
}

#[utoipa::path(post, path = "/api/sort/sessions/propose", responses((status = 200, body = RunRow), (status = 400, description = "no unsorted sessions"), (status = 409, description = "a run is still running")))]
pub async fn propose_sessions(State(state): State<AppState>) -> ServiceResult<Json<RunRow>> {
    Ok(Json(crate::services::sort_sessions::propose_sessions(&state).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct AcceptAllIn {
    pub run_id: Option<i64>,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/sort/accept-all", request_body = AcceptAllIn, responses((status = 200, body = Vec<sort::AcceptAllLine>)))]
pub async fn accept_all(State(state): State<AppState>, body: Option<Json<AcceptAllIn>>) -> ServiceResult<Json<Vec<sort::AcceptAllLine>>> {
    let body = body.map(|b| b.0).unwrap_or(AcceptAllIn { run_id: None, dry_run: true });
    Ok(Json(sort::accept_all(&state, body.run_id, "rom", body.dry_run).await?))
}

#[utoipa::path(post, path = "/api/sort/weekly", responses((status = 200, body = sort::WeeklyReport), (status = 409, description = "a worker run is still running")))]
pub async fn weekly(State(state): State<AppState>) -> ServiceResult<Json<sort::WeeklyReport>> {
    Ok(Json(sort::weekly(&state, crate::util::time::now_ms()).await?))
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

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AppliedQuery {
    pub limit: Option<i64>,
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct UndoBody {
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(get, path = "/api/sort/applied", params(AppliedQuery), responses((status = 200, body = Vec<AppliedView>)))]
pub async fn applied(State(state): State<AppState>, Query(q): Query<AppliedQuery>) -> ServiceResult<Json<Vec<AppliedView>>> {
    Ok(Json(topic_change::list_applied(&state, q.limit).await?))
}

#[utoipa::path(post, path = "/api/sort/applied/{id}/undo", params(("id" = i64, Path)), request_body = UndoBody, responses((status = 200, body = UndoOut), (status = 404), (status = 409, description = "a later change depends on it, or it was undone")))]
pub async fn undo(State(state): State<AppState>, Path(id): Path<i64>, body: Option<Json<UndoBody>>) -> ServiceResult<Json<UndoOut>> {
    let dry_run = body.map(|b| b.0.dry_run).unwrap_or(true);
    Ok(Json(topic_change::undo(&state, id, dry_run).await?))
}
