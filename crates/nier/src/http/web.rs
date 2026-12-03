use crate::AppState;
use crate::services::web;
use axum::extract::{Request, State};
use axum::response::Response;

pub async fn fallback(State(state): State<AppState>, req: Request) -> Response {
    web::serve(state.config.web_dir.as_deref(), req).await
}
