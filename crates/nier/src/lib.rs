pub mod config;
pub mod db;
pub mod engine;
pub mod error;
pub mod http;
pub mod internal;
pub mod services;

use axum::Router;
use axum::routing::get;
use std::sync::Arc;
use utoipa::OpenApi;

#[derive(Clone)]
pub struct AppState {
    pub pool: db::Pool,
    pub config: Arc<config::Config>,
}

#[derive(OpenApi)]
#[openapi(paths(http::health::get), components(schemas(http::health::HealthOut)))]
pub struct ApiDoc;

pub fn api_yaml() -> String {
    ApiDoc::openapi().to_yaml().expect("api.yaml")
}

pub fn router(state: AppState) -> Router {
    Router::new().route("/api/health", get(http::health::get)).with_state(state)
}
