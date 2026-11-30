pub mod cli;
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
    pub bus: services::stream::Bus,
    pub engine: Arc<dyn engine::Engine>,
    pub sink: Arc<dyn services::bugs::BugSink>,
    pub workers: Arc<services::workers::Registry>,
    pub pending_waiters: Arc<services::pending::Waiters>,
}

impl AppState {
    pub fn new(pool: db::Pool, config: Arc<config::Config>, engine: Arc<dyn engine::Engine>, sink: Arc<dyn services::bugs::BugSink>) -> Self {
        Self { pool, config, bus: services::stream::Bus::default(), engine, sink, workers: Arc::new(services::workers::Registry::default()), pending_waiters: Arc::new(services::pending::Waiters::default()) }
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(http::health::get, http::topics::list, http::topics::create, http::topics::pause, http::topics::done, http::topics::resume, http::conversation::events, http::conversation::search, http::stream::get, http::conversation::post_message, http::conversation::interrupt),
    components(schemas(http::health::HealthOut, http::topics::CreateTopic, services::topics::TopicView, services::topics::TopicKind, db::topics::TopicRow, db::topics::ThreadRow, db::events::SearchHit, services::conversation::EventView, services::stream::StreamMsg, http::conversation::MessageIn, http::conversation::MessageOut))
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
        .route("/api/threads/{id}/events", get(http::conversation::events))
        .route("/api/threads/{id}/messages", post(http::conversation::post_message))
        .route("/api/threads/{id}/interrupt", post(http::conversation::interrupt))
        .route("/api/search", get(http::conversation::search))
        .route("/api/stream", get(http::stream::get))
        .with_state(state)
}
