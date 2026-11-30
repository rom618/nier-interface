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
    pub client_token: Arc<String>,
    pub signin: Arc<dyn services::auth::Signin>,
}

impl AppState {
    pub fn new(pool: db::Pool, config: Arc<config::Config>, engine: Arc<dyn engine::Engine>, sink: Arc<dyn services::bugs::BugSink>) -> Self {
        let signin: Arc<dyn services::auth::Signin> = Arc::new(services::auth::CielSignin::new(&config.ciel_url));
        Self {
            client_token: Arc::new(services::auth::random_token()),
            signin, pool, config, bus: services::stream::Bus::default(), engine, sink, workers: Arc::new(services::workers::Registry::default()), pending_waiters: Arc::new(services::pending::Waiters::default()),
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(http::health::get, http::topics::list, http::topics::create, http::topics::pause, http::topics::done, http::topics::resume, http::conversation::events, http::conversation::search, http::stream::get, http::conversation::post_message, http::conversation::interrupt, http::pending::list, http::pending::answer, http::auth::ciel, http::workers::snapshot, http::topics::archive, http::topics::unarchive),
    components(schemas(http::health::HealthOut, http::topics::CreateTopic, services::topics::TopicView, services::topics::TopicKind, db::topics::TopicRow, db::topics::ThreadRow, db::events::SearchHit, services::conversation::EventView, services::stream::StreamMsg, http::conversation::MessageIn, http::conversation::MessageOut, services::pending::PendingView, services::pending::AnswerIn, services::pending::AnswerOut, services::topics::ThreadView, services::live::WorkerSnapshot))
)]
pub struct ApiDoc;

pub fn api_yaml() -> String {
    ApiDoc::openapi().to_yaml().expect("api.yaml")
}

pub fn router(state: AppState) -> Router {
    let protected = Router::new()
        .route("/api/topics", get(http::topics::list).post(http::topics::create))
        .route("/api/threads/{id}/pause", post(http::topics::pause))
        .route("/api/threads/{id}/done", post(http::topics::done))
        .route("/api/threads/{id}/resume", post(http::topics::resume))
        .route("/api/threads/{id}/events", get(http::conversation::events))
        .route("/api/threads/{id}/messages", post(http::conversation::post_message))
        .route("/api/threads/{id}/interrupt", post(http::conversation::interrupt))
        .route("/api/workers", get(http::workers::snapshot))
        .route("/api/topics/{id}/archive", post(http::topics::archive))
        .route("/api/topics/{id}/unarchive", post(http::topics::unarchive))
        .route("/api/pending", get(http::pending::list))
        .route("/api/pending/{id}/answer", post(http::pending::answer))
        .route("/api/search", get(http::conversation::search))
        .route("/api/stream", get(http::stream::get))
        .layer(axum::middleware::from_fn_with_state(state.clone(), http::auth::require_person));
    Router::new()
        .route("/api/health", get(http::health::get))
        .route("/auth/ciel", get(http::auth::ciel))
        .merge(protected)
        .with_state(state)
}
