pub mod config;
pub mod db;
pub mod engine;
pub mod error;
pub mod http;
pub mod internal;
pub mod services;

use axum::Router;
use axum::routing::{get, post};
use std::sync::Arc;
use utoipa::OpenApi;

#[derive(Clone)]
pub struct AppState {
    pub pool: db::Pool,
    pub config: Arc<config::Config>,
}

#[derive(OpenApi)]
#[openapi(
    paths(http::health::get, http::topics::list, http::topics::create, http::topics::pause, http::topics::done, http::topics::resume),
    components(schemas(http::health::HealthOut, http::topics::CreateTopic, services::topics::TopicView, services::topics::TopicKind, db::topics::TopicRow, db::topics::ThreadRow))
)]
pub struct ApiDoc;

pub fn api_yaml() -> String {
    ApiDoc::openapi().to_yaml().expect("api.yaml")
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/health", get(http::health::get))
        .route("/api/topics", get(http::topics::list).post(http::topics::create))
        .route("/api/threads/{id}/pause", post(http::topics::pause))
        .route("/api/threads/{id}/done", post(http::topics::done))
        .route("/api/threads/{id}/resume", post(http::topics::resume))
        .with_state(state)
}
