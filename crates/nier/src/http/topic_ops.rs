use crate::AppState;
use crate::error::ServiceResult;
use crate::services::topic_ops::{self, ModelOut};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};

#[derive(Deserialize, ToSchema)]
pub struct ModeIn {
    pub mode: String,
}

#[derive(Deserialize, ToSchema)]
pub struct EngineIn {
    pub engine: String,
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

#[derive(Deserialize, ToSchema)]
pub struct ModelIn {
    #[serde(default, deserialize_with = "present")]
    pub model: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub effort: Option<Option<String>>,
}

#[derive(Deserialize, IntoParams)]
pub struct FilesQuery {
    pub q: Option<String>,
}

#[utoipa::path(post, path = "/api/threads/{id}/mode", params(("id" = i64, Path)), request_body = ModeIn, responses((status = 200, description = "{mode}; the worker restarts with the new mode on the next message"), (status = 400), (status = 404), (status = 409, description = "worker busy")))]
pub async fn mode(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<ModeIn>) -> ServiceResult<Json<Value>> {
    Ok(Json(json!({"mode": topic_ops::set_mode(&state, id, &body.mode).await?})))
}

#[utoipa::path(post, path = "/api/topics/{id}/engine", params(("id" = i64, Path)), request_body = EngineIn, responses((status = 200, description = "{engine}"), (status = 400), (status = 404)))]
pub async fn engine(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<EngineIn>) -> ServiceResult<Json<Value>> {
    Ok(Json(json!({"engine": topic_ops::set_engine(&state, id, &body.engine).await?})))
}

#[utoipa::path(post, path = "/api/topics/{id}/model", params(("id" = i64, Path)), request_body = ModelIn, responses((status = 200, body = ModelOut, description = "an absent field stays, null returns to the default; applies is now, after_turn or next_start"), (status = 400, description = "invalid model or effort"), (status = 404)))]
pub async fn model(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<ModelIn>) -> ServiceResult<Json<ModelOut>> {
    Ok(Json(topic_ops::set_model_effort(&state, id, body.model, body.effort).await?))
}

#[utoipa::path(get, path = "/api/topics/{id}/files", params(("id" = i64, Path), FilesQuery), responses((status = 200, body = Vec<String>), (status = 404)))]
pub async fn files(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<FilesQuery>) -> ServiceResult<Json<Vec<String>>> {
    Ok(Json(topic_ops::files(&state, id, q.q.as_deref().unwrap_or("")).await?))
}
