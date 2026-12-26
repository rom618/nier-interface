use crate::AppState;
use crate::error::ServiceResult;
use crate::services::roadmap::{self, Roadmap};
use axum::Json;
use axum::extract::{Query, State};
use serde::Deserialize;
use utoipa::IntoParams;

#[derive(Deserialize, IntoParams)]
pub struct RoadmapQuery {
    /// One topic; every active topic that is not private when absent.
    pub topic: Option<i64>,
}

#[utoipa::path(get, path = "/api/roadmap", tag = "browser", params(RoadmapQuery), responses((status = 200, body = Roadmap), (status = 404)))]
pub async fn get(State(state): State<AppState>, Query(q): Query<RoadmapQuery>) -> ServiceResult<Json<Roadmap>> {
    Ok(Json(roadmap::read(&state, q.topic).await?))
}
