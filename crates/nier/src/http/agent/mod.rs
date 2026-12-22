pub mod items;
pub mod scratch;
pub mod sort;
pub mod spec;
pub mod todo;
pub mod topics;
pub mod transcripts;
pub mod usage;
pub mod writes;

use crate::AppState;
use crate::error::{AgentError, ServiceError, ServiceResult};
use crate::services::agent_keys::{self, AgentKey};
use crate::services::agent_log;
use crate::services::bugs::{self, BugKind};
use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, MatchedPath, Request, State};
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::future::Future;

pub fn yes() -> bool {
    true
}

pub struct AgentJson<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for AgentJson<T> {
    type Rejection = AgentError;

    async fn from_request(req: Request, state: &S) -> Result<Self, AgentError> {
        let bytes = Bytes::from_request(req, state).await.map_err(|e| AgentError(ServiceError::BadRequest(format!("unreadable body: {e}"))))?;
        let slice: &[u8] = if bytes.iter().all(u8::is_ascii_whitespace) { b"{}" } else { &bytes };
        serde_json::from_slice(slice).map(AgentJson).map_err(|e| AgentError(ServiceError::BadRequest(format!("bad json: {e}"))))
    }
}

pub struct WriteKey(pub AgentKey);

impl<S: Send + Sync> FromRequestParts<S> for WriteKey {
    type Rejection = AgentError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AgentError> {
        let key = parts.extensions.get::<AgentKey>().cloned().ok_or(AgentError(ServiceError::Unauthorized))?;
        if key.can_write() { Ok(WriteKey(key)) } else { Err(AgentError(ServiceError::Forbidden("this key is read-only".into()))) }
    }
}

pub struct Done {
    pub body: Value,
    pub summary: String,
    pub applied_id: Option<i64>,
}

pub fn done<T: Serialize>(body: &T, summary: String, applied_id: Option<i64>) -> ServiceResult<Done> {
    Ok(Done { body: serde_json::to_value(body).map_err(|e| ServiceError::Internal(e.to_string()))?, summary, applied_id })
}

pub fn actor(key: &AgentKey) -> String {
    format!("agent:{}", key.name)
}

pub async fn write(state: &AppState, key: &AgentKey, route: &str, dry_run: bool, work: impl Future<Output = ServiceResult<Done>>) -> Result<Json<Value>, AgentError> {
    match work.await {
        Ok(d) => {
            if !dry_run {
                agent_log::record(state, &key.name, route, 200, &d.summary, d.applied_id).await;
            }
            Ok(Json(d.body))
        }
        Err(e) => {
            if !dry_run {
                agent_log::record(state, &key.name, route, e.status().as_u16(), &format!("failed: {e}"), None).await;
            }
            Err(e.into())
        }
    }
}

pub async fn require_agent(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let route = req.extensions().get::<MatchedPath>().map(|m| m.as_str().to_string()).unwrap_or_else(|| req.uri().path().to_string());
    let method = req.method().clone();
    let token = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, t)| t.trim().to_string());
    let Some(token) = token else { return AgentError(ServiceError::Unauthorized).into_response() };
    match agent_keys::verify(&state.pool, &token).await {
        Ok(Some(key)) => {
            req.extensions_mut().insert(key);
        }
        Ok(None) => return AgentError(ServiceError::Unauthorized).into_response(),
        Err(e) => return AgentError(e).into_response(),
    }
    let res = next.run(req).await;
    if res.status().is_server_error() {
        bugs::report(&state, BugKind::AgentRouteFailed, Some(&route), &format!("{method} {route} answered {}", res.status())).await;
    }
    res
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/api/agent", get(spec::get))
        .route("/api/agent/topics", get(topics::list).post(topics::create))
        .route("/api/agent/topics/{reference}", get(topics::get))
        .route("/api/agent/topics/{reference}/rename", post(topics::rename))
        .route("/api/agent/topics/{reference}/archive", post(topics::archive))
        .route("/api/agent/topics/{reference}/merge", post(topics::merge))
        .route("/api/agent/topics/{reference}/move", post(topics::move_under))
        .route("/api/agent/topics/{reference}/info", post(topics::info))
        .route("/api/agent/topics/{reference}/folder", get(topics::folder))
        .route("/api/agent/topics/{reference}/folder/raw", get(topics::folder_raw))
        .route("/api/agent/search", get(topics::search_all))
        .route("/api/agent/usage", get(usage::usage))
        .route("/api/agent/stats", get(usage::stats))
        .route("/api/agent/threads/{id}/events", get(topics::thread_events))
        .route("/api/agent/threads/{id}/events/move", post(topics::move_events))
        .route("/api/agent/threads/{id}/move", post(topics::move_thread))
        .route("/api/agent/threads/{id}/rename", post(topics::rename_thread))
        .route("/api/agent/threads/{id}/archive", post(topics::archive_thread))
        .route("/api/agent/threads/{id}/unarchive", post(topics::unarchive_thread))
        .route("/api/agent/threads", post(topics::thread_create))
        .route("/api/agent/threads/{id}/engine", post(topics::thread_engine))
        .route("/api/agent/threads/{id}/worker", get(topics::thread_worker))
        .route("/api/agent/transcripts", get(transcripts::list))
        .route("/api/agent/transcripts/scan", post(transcripts::scan))
        .route("/api/agent/transcripts/groups/attach", post(transcripts::groups_attach))
        .route("/api/agent/transcripts/{id}/attach", post(transcripts::attach))
        .route("/api/agent/transcripts/{id}/cull", post(transcripts::cull))
        .route("/api/agent/scratch/sweep", post(scratch::sweep))
        .route("/api/agent/todo/import", post(todo::import))
        .route("/api/agent/items", get(items::list).post(items::create))
        .route("/api/agent/items/{id}/close", post(items::close))
        .route("/api/agent/items/{id}/reopen", post(items::reopen))
        .route("/api/agent/items/{id}/update", post(items::update))
        .route("/api/agent/items/{id}/owner", post(items::owner))
        .route("/api/agent/sort/runs", get(sort::runs))
        .route("/api/agent/sort/proposals", get(sort::proposals))
        .route("/api/agent/sort/propose", post(sort::propose))
        .route("/api/agent/sort/sessions/propose", post(sort::propose_sessions))
        .route("/api/agent/sort/accept-all", post(sort::accept_all))
        .route("/api/agent/sort/proposals/{id}/accept", post(sort::accept))
        .route("/api/agent/sort/proposals/{id}/refuse", post(sort::refuse))
        .route("/api/agent/sort/applied", get(sort::applied))
        .route("/api/agent/undo/{id}", post(sort::undo))
        .route("/api/agent/writes", get(writes::list))
        .route_layer(axum::middleware::from_fn_with_state(state, require_agent))
}
