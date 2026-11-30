use crate::AppState;
use crate::error::ServiceResult;
use crate::services::slots::{self, SlotsView};
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct PutSlots {
    pub slots: Vec<Option<i64>>,
}

#[derive(Deserialize, ToSchema)]
pub struct PinIn {
    pub pinned: bool,
}

#[utoipa::path(get, path = "/api/slots", responses((status = 200, body = SlotsView)))]
pub async fn get(State(state): State<AppState>) -> ServiceResult<Json<SlotsView>> {
    Ok(Json(slots::get(&state).await?))
}

#[utoipa::path(put, path = "/api/slots", request_body = PutSlots, responses((status = 200, body = SlotsView), (status = 400), (status = 409, description = "a pinned slot would change")))]
pub async fn put(State(state): State<AppState>, Json(body): Json<PutSlots>) -> ServiceResult<Json<SlotsView>> {
    Ok(Json(slots::put(&state, body.slots).await?))
}

#[utoipa::path(post, path = "/api/slots/{n}/pin", params(("n" = i64, Path)), request_body = PinIn, responses((status = 200, body = SlotsView), (status = 404), (status = 409)))]
pub async fn pin(State(state): State<AppState>, Path(n): Path<i64>, Json(body): Json<PinIn>) -> ServiceResult<Json<SlotsView>> {
    Ok(Json(slots::pin(&state, n, body.pinned).await?))
}
