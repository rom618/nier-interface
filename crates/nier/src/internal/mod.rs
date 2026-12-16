use crate::AppState;
use crate::db::workers::{self as workers_q, WorkerRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bugs::{self, BugKind};
use crate::services::{buttons, conversation, pending, workers};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

pub const TOKEN_HEADER: &str = "x-nier-worker";

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/internal/button", post(button))
        .route("/internal/permission", post(permission))
        .route("/internal/history", get(history))
        .route("/internal/history/event", get(history_event))
        .route("/internal/search-all", get(search_all))
        .route("/internal/items", get(topic_items))
        .route("/internal/status", post(status))
        .route("/internal/topics", get(topic_list))
        .route("/internal/message", post(message_topic))
        .with_state(state)
}

#[derive(Deserialize)]
struct MessageIn {
    topic: Option<Value>,
    slot: Option<i64>,
    thread: Option<i64>,
    text: String,
}

async fn message_topic(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<MessageIn>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let topic = body.topic.as_ref().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
    let target = crate::services::topic_messages::Target { topic: topic.as_deref(), slot: body.slot, thread: body.thread };
    let sent = crate::services::topic_messages::send(&state, worker.thread_id, target, &body.text).await?;
    Ok(Json(json!(sent)))
}

async fn worker_of(state: &AppState, headers: &HeaderMap) -> ServiceResult<WorkerRow> {
    let token = headers.get(TOKEN_HEADER).and_then(|v| v.to_str().ok()).ok_or(ServiceError::Unauthorized)?;
    workers_q::by_token_hash(&state.pool, &workers::token_hash(token)).await?.ok_or(ServiceError::Unauthorized)
}

#[derive(Deserialize)]
struct ButtonIn {
    verb: String,
    text: String,
    data: Option<Value>,
}

async fn button(State(state): State<AppState>, headers: HeaderMap, Json(body): Json<ButtonIn>) -> ServiceResult<Json<Value>> {
    let worker = match worker_of(&state, &headers).await {
        Ok(w) => w,
        Err(e) => {
            bugs::report(&state, BugKind::ButtonFromUnknownWorker, None, "button pressed with an unknown worker token").await;
            return Err(e);
        }
    };
    Ok(Json(buttons::press(&state, &worker, &body.verb, &body.text, body.data).await?))
}

async fn permission(State(state): State<AppState>, headers: HeaderMap, Json(payload): Json<Value>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let decision = pending::hold_permission(&state, worker.thread_id, worker.id, payload).await?;
    Ok(Json(pending::decision_json(&decision)))
}

#[derive(Deserialize)]
struct HistoryQuery {
    q: String,
    limit: Option<i64>,
}

async fn history(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<HistoryQuery>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let thread = crate::db::topics::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let hits = conversation::history_search(&state, &q.q, q.limit, thread.topic_id).await?;
    Ok(Json(json!({"hits": hits})))
}

async fn search_all(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<HistoryQuery>) -> ServiceResult<Json<Value>> {
    worker_of(&state, &headers).await?;
    Ok(Json(json!({"hits": conversation::search_all(&state, &q.q, q.limit).await?})))
}

#[derive(Deserialize)]
struct EventQuery {
    id: i64,
}

async fn history_event(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<EventQuery>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let thread = crate::db::topics::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(Json(json!({"event": conversation::history_event(&state, q.id, thread.topic_id).await?})))
}

async fn status(State(state): State<AppState>, headers: HeaderMap, Json(meta): Json<crate::services::live::WorkerMeta>) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let (meta, context) = match state.workers.get(worker.thread_id).filter(|r| r.worker_id == worker.id) {
        Some(running) => {
            let read = crate::services::live::main_context(&state, &running).await;
            (crate::services::live::with_context_read(meta, read.as_ref()), crate::services::live::tokens_of(&running, read.as_ref()))
        }
        None => (meta, 0),
    };
    workers::set_meta(&state, worker.thread_id, worker.id, meta, context);
    Ok(Json(json!({"ok": true})))
}

async fn topic_list(State(state): State<AppState>, headers: HeaderMap) -> ServiceResult<Json<Value>> {
    worker_of(&state, &headers).await?;
    let slots: std::collections::HashMap<i64, i64> = crate::db::slots::all(&state.pool).await?.into_iter().filter_map(|(slot, topic, _)| topic.map(|t| (t, slot))).collect();
    let list: Vec<Value> = crate::services::topics::chat_topic_list(&state, 200).await?.into_iter().map(|t| json!({"id": t.id, "name": t.name, "kind": t.kind, "goal": t.goal, "last_active": t.updated, "slot": slots.get(&t.id)})).collect();
    Ok(Json(json!({"topics": list})))
}

async fn topic_items(State(state): State<AppState>, headers: HeaderMap) -> ServiceResult<Json<Value>> {
    let worker = worker_of(&state, &headers).await?;
    let thread = crate::db::topics::get_thread(&state.pool, worker.thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(Json(json!({"items": crate::services::items::open_todo(&state, thread.topic_id).await?})))
}

pub async fn serve(state: AppState) -> anyhow::Result<()> {
    let path = state.config.socket_path.clone();
    serve_at(state, &path).await
}

pub fn bind(path: &Path) -> anyhow::Result<tokio::net::UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let _ = std::fs::remove_file(path);
    let listener = tokio::net::UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub async fn serve_at(state: AppState, path: &Path) -> anyhow::Result<()> {
    let listener = bind(path)?;
    axum::serve(listener, router(state)).await?;
    Ok(())
}
