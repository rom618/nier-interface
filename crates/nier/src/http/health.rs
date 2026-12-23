use crate::AppState;
use crate::services::boot_status::HealthPhase;
use crate::services::health;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct HealthOut {
    pub ok: bool,
    pub phase: HealthPhase,
    pub pid: u32,
    pub workers: usize,
    pub db: bool,
    pub disk_full: bool,
    pub disk_free: u64,
    pub delivering: usize,
    pub build: &'static str,
    pub api: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of: Option<i64>,
}

#[utoipa::path(get, path = "/api/health", responses((status = 200, body = HealthOut), (status = 503, body = HealthOut)))]
pub async fn get(State(state): State<AppState>) -> (StatusCode, Json<HealthOut>) {
    let h = health::check(&state).await;
    let status = if h.ok || h.mirror { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    let out = HealthOut {
        ok: h.ok,
        phase: HealthPhase::Ready,
        pid: std::process::id(),
        workers: h.workers,
        db: h.db,
        disk_full: h.disk_full,
        disk_free: h.disk_free,
        delivering: h.delivering,
        build: crate::BUILD_ID,
        api: crate::API_VERSION,
        mirror: h.mirror.then_some(true),
        as_of: h.as_of,
    };
    (status, Json(out))
}
