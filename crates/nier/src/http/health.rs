use crate::AppState;
use crate::services::health;
use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct HealthOut {
    pub ok: bool,
    pub workers: usize,
    pub db: bool,
    pub delivering: usize,
    pub build: &'static str,
    pub api: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of: Option<i64>,
}

#[utoipa::path(get, path = "/api/health", responses((status = 200, body = HealthOut)))]
pub async fn get(State(state): State<AppState>) -> Json<HealthOut> {
    let h = health::check(&state).await;
    Json(HealthOut {
        ok: h.ok,
        workers: h.workers,
        db: h.db,
        delivering: h.delivering,
        build: crate::BUILD_ID,
        api: crate::API_VERSION,
        mirror: h.mirror.then_some(true),
        as_of: h.as_of,
    })
}
