use crate::AppState;
use crate::error::ServiceResult;
use crate::services::claude_version;
use crate::services::update::{self, StatusView};
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct StartedOut {
    pub started: bool,
}

#[utoipa::path(get, path = "/api/update", responses((status = 200, body = StatusView)))]
pub async fn get(State(state): State<AppState>) -> Json<StatusView> {
    Json(claude_version::status(&state.config, &state.update).await)
}

#[utoipa::path(post, path = "/api/update", responses((status = 202, body = StartedOut), (status = 404, description = "this machine does not update itself"), (status = 409, description = "an update is already running")))]
pub async fn start(State(state): State<AppState>) -> ServiceResult<(StatusCode, Json<StartedOut>)> {
    update::start(&state.config).await?;
    Ok((StatusCode::ACCEPTED, Json(StartedOut { started: true })))
}
