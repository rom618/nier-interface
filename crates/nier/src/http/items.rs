use crate::AppState;
use crate::error::ServiceResult;
use crate::services::auth::Person;
use crate::services::items::{self, ItemAnswer, ItemView};
use crate::services::item_actions;
use crate::services::scratch_sweep;
use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use crate::services::todo_import::{self, ImportReport};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use utoipa::{IntoParams, ToSchema};

#[derive(Deserialize, IntoParams)]
pub struct ItemsQuery {
    pub topic: Option<i64>,
    pub blocking: Option<bool>,
    pub all: Option<bool>,
}

#[utoipa::path(get, path = "/api/items", params(ItemsQuery), responses((status = 200, body = Vec<ItemView>)))]
pub async fn list(State(state): State<AppState>, Query(q): Query<ItemsQuery>) -> ServiceResult<Json<Vec<ItemView>>> {
    Ok(Json(items::list(&state, q.topic, q.blocking, q.all.unwrap_or(false)).await?))
}

#[derive(Deserialize, IntoParams)]
pub struct ClosedQuery {
    /// One topic; every topic when absent.
    pub topic: Option<i64>,
}

#[utoipa::path(get, path = "/api/items/closed", params(ClosedQuery), responses((status = 200, body = Vec<items::ClosedItem>, description = "items closed or dismissed in the last 30 days, newest first")))]
pub async fn closed(State(state): State<AppState>, Query(q): Query<ClosedQuery>) -> ServiceResult<Json<Vec<items::ClosedItem>>> {
    Ok(Json(items::closed_recent(&state, q.topic).await?))
}

#[utoipa::path(post, path = "/api/items/{id}/answer", params(("id" = i64, Path)), request_body = ItemAnswer, responses((status = 200, body = ItemView), (status = 400), (status = 404), (status = 409)))]
pub async fn answer(State(state): State<AppState>, Extension(person): Extension<Person>, Path(id): Path<i64>, Json(body): Json<ItemAnswer>) -> ServiceResult<Json<ItemView>> {
    if let Some(view) = scratch_sweep::answer_if_worktree(&state, id, &body).await? {
        return Ok(Json(view));
    }
    Ok(Json(item_actions::answer(&state, id, body, &person.session).await?))
}

#[utoipa::path(get, path = "/api/items/{id}/preview", params(("id" = i64, Path)), responses((status = 200, description = "{summary}: what accepting the proposal will do; nothing is written"), (status = 400, description = "not a proposal, or the proposal cannot be applied as it stands"), (status = 404), (status = 409, description = "a topic name is taken, or a worker is busy")))]
pub async fn preview(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Value>> {
    Ok(Json(json!({"summary": item_actions::preview(&state, id).await?})))
}

#[utoipa::path(post, path = "/api/items/{id}/undo", params(("id" = i64, Path)), responses((status = 200, body = ItemView), (status = 404), (status = 409)))]
pub async fn undo(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ItemView>> {
    Ok(Json(item_actions::undo(&state, id).await?))
}

#[utoipa::path(post, path = "/api/items/{id}/dismiss", params(("id" = i64, Path)), responses((status = 200, body = ItemView), (status = 404), (status = 409)))]
pub async fn dismiss(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ItemView>> {
    Ok(Json(item_actions::dismiss(&state, id).await?))
}

#[utoipa::path(post, path = "/api/items/{id}/run", params(("id" = i64, Path)), responses((status = 200, body = ItemView), (status = 400), (status = 404), (status = 409, description = "already ran, or sudo without a polkit agent")))]
pub async fn run(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ItemView>> {
    Ok(Json(crate::services::scripts::run(&state, id).await?))
}

#[utoipa::path(get, path = "/api/topics/{id}/outbox", params(("id" = i64, Path)), responses((status = 200, body = Vec<ItemView>)))]
pub async fn outbox(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Vec<ItemView>>> {
    Ok(Json(items::outbox(&state, id).await?))
}

#[utoipa::path(post, path = "/api/topics/{id}/items/send", params(("id" = i64, Path)), responses((status = 200), (status = 404)))]
pub async fn send(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Value>> {
    Ok(Json(json!({"sent": items::send_topic(&state, id).await?})))
}

#[derive(Deserialize, ToSchema)]
pub struct TodoImportIn {
    pub dry_run: Option<bool>,
    pub map: Option<HashMap<String, String>>,
}

#[utoipa::path(post, path = "/api/todo/import", request_body = TodoImportIn, responses((status = 200, body = ImportReport), (status = 400, description = "bad map key or target")))]
pub async fn import(State(state): State<AppState>, body: Option<Json<TodoImportIn>>) -> ServiceResult<Json<ImportReport>> {
    let body = body.map(|b| b.0).unwrap_or(TodoImportIn { dry_run: None, map: None });
    Ok(Json(todo_import::run(&state, body.dry_run.unwrap_or(true), &body.map.unwrap_or_default()).await?))
}
