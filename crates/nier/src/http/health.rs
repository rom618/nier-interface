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
}

#[utoipa::path(get, path = "/api/health", responses((status = 200, body = HealthOut)))]
pub async fn get(State(state): State<AppState>) -> Json<HealthOut> {
    let h = health::check(&state).await;
    Json(HealthOut { ok: h.ok, workers: h.workers, db: h.db })
}
