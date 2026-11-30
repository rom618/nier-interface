use crate::AppState;
use crate::error::ServiceResult;
use crate::services::auth::Person;
use crate::services::items::{self, ItemAnswer, ItemView};
use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::IntoParams;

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

#[utoipa::path(post, path = "/api/items/{id}/answer", params(("id" = i64, Path)), request_body = ItemAnswer, responses((status = 200, body = ItemView), (status = 400), (status = 404), (status = 409)))]
pub async fn answer(State(state): State<AppState>, Extension(person): Extension<Person>, Path(id): Path<i64>, Json(body): Json<ItemAnswer>) -> ServiceResult<Json<ItemView>> {
    Ok(Json(items::answer(&state, id, body, &person.session).await?))
}

#[utoipa::path(post, path = "/api/items/{id}/undo", params(("id" = i64, Path)), responses((status = 200, body = ItemView), (status = 404), (status = 409)))]
pub async fn undo(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ItemView>> {
    Ok(Json(items::undo(&state, id).await?))
}

#[utoipa::path(post, path = "/api/items/{id}/dismiss", params(("id" = i64, Path)), responses((status = 200, body = ItemView), (status = 404), (status = 409)))]
pub async fn dismiss(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ItemView>> {
    Ok(Json(items::dismiss(&state, id).await?))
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

#[utoipa::path(post, path = "/api/todo/sync", responses((status = 200, description = "{added, closed}")))]
pub async fn sync(State(state): State<AppState>) -> ServiceResult<Json<Value>> {
    let r = crate::services::todo::sync(&state).await?;
    Ok(Json(json!({"added": r.added, "closed": r.closed})))
}
