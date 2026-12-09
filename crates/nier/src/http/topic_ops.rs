use crate::AppState;
use crate::error::ServiceResult;
use crate::services::topic_change::ChangeOut;
use crate::services::split::{SplitOut, SplitPart};
use crate::services::topic_ops::{self, EngineView, ModelOut};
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

fn yes() -> bool {
    true
}

#[derive(Deserialize, ToSchema)]
pub struct MoveThreadIn {
    pub topic_id: i64,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/threads/{id}/move", params(("id" = i64, Path)), request_body = MoveThreadIn, responses((status = 200, body = ChangeOut, description = "dry_run defaults to true; apply with dry_run false, undo through POST /api/sort/applied/{id}/undo"), (status = 404), (status = 409, description = "the thread works or waits for an answer, is the only thread of its topic (move the topic instead, merge), or is already there")))]
pub async fn move_thread(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<MoveThreadIn>) -> ServiceResult<Json<ChangeOut>> {
    Ok(Json(topic_ops::move_thread(&state, id, body.topic_id, "rom", body.dry_run).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct RenameThreadIn {
    pub title: String,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/threads/{id}/rename", params(("id" = i64, Path)), request_body = RenameThreadIn, responses((status = 200, body = ChangeOut, description = "dry_run defaults to true; apply with dry_run false, undo through POST /api/sort/applied/{id}/undo"), (status = 400, description = "title empty, over 100 characters, or with a slash or newline"), (status = 404), (status = 409, description = "another thread of the topic has that title")))]
pub async fn rename_thread(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<RenameThreadIn>) -> ServiceResult<Json<ChangeOut>> {
    Ok(Json(topic_ops::rename_thread(&state, id, &body.title, "rom", body.dry_run).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct ArchiveThreadIn {
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/threads/{id}/archive", params(("id" = i64, Path)), request_body = ArchiveThreadIn, responses((status = 200, body = ChangeOut, description = "dry_run defaults to true; the thread leaves the thread list for its archived threads; undo through POST /api/sort/applied/{id}/undo"), (status = 404), (status = 409, description = "the thread has a running session")))]
pub async fn archive_thread(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<ArchiveThreadIn>) -> ServiceResult<Json<ChangeOut>> {
    Ok(Json(topic_ops::archive_thread(&state, id, true, "rom", body.dry_run).await?))
}

#[utoipa::path(post, path = "/api/threads/{id}/unarchive", params(("id" = i64, Path)), request_body = ArchiveThreadIn, responses((status = 200, body = ChangeOut, description = "dry_run defaults to true; the thread goes back to the thread list"), (status = 404)))]
pub async fn unarchive_thread(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<ArchiveThreadIn>) -> ServiceResult<Json<ChangeOut>> {
    Ok(Json(topic_ops::archive_thread(&state, id, false, "rom", body.dry_run).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct SplitIn {
    pub parts: Vec<SplitPart>,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/topics/{id}/split", params(("id" = i64, Path)), request_body = SplitIn, responses((status = 200, body = SplitOut, description = "dry_run defaults to true; each part makes a task topic and takes whole threads and at most one message range of another thread as its new thread; a topic left with no thread is archived; undo through POST /api/sort/applied/{id}/undo"), (status = 400, description = "bad name, unknown thread, a thread in two parts, a range that is not a span of its thread, or Chat losing its conversation"), (status = 404), (status = 409, description = "a name is taken, the topic is archived, or a thread works or waits for an answer")))]
pub async fn split(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<SplitIn>) -> ServiceResult<Json<SplitOut>> {
    Ok(Json(crate::services::split::apply(&state, id, body.parts, "rom", None, body.dry_run).await?))
}

#[derive(Deserialize, IntoParams)]
pub struct FilesQuery {
    pub q: Option<String>,
}

#[utoipa::path(post, path = "/api/threads/{id}/mode", params(("id" = i64, Path)), request_body = ModeIn, responses((status = 200, description = "{mode}; the worker restarts with the new mode on the next message"), (status = 400), (status = 404), (status = 409, description = "worker busy, or the engine has no permission modes and the mode is not auto")))]
pub async fn mode(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<ModeIn>) -> ServiceResult<Json<Value>> {
    Ok(Json(json!({"mode": topic_ops::set_mode(&state, id, &body.mode).await?})))
}

#[utoipa::path(post, path = "/api/topics/{id}/engine", params(("id" = i64, Path)), request_body = EngineIn, responses((status = 200, description = "{engine, perm_mode}; with the external permission judge, an engine without permission modes moves the topic to auto and each thread shows a notice"), (status = 400), (status = 404), (status = 409, description = "the engine has no permission modes and the topic's mode is not auto (judge nier)")))]
pub async fn engine(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<EngineIn>) -> ServiceResult<Json<Value>> {
    let (engine, perm_mode) = topic_ops::set_engine(&state, id, &body.engine).await?;
    Ok(Json(json!({"engine": engine, "perm_mode": perm_mode})))
}

#[utoipa::path(post, path = "/api/topics/{id}/model", params(("id" = i64, Path)), request_body = ModelIn, responses((status = 200, body = ModelOut, description = "an absent field stays, null returns to the default; applies is now, after_turn or next_start"), (status = 400, description = "invalid model or effort"), (status = 404), (status = 409, description = "the topic's engine takes no model or no effort from Nier")))]
pub async fn model(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<ModelIn>) -> ServiceResult<Json<ModelOut>> {
    Ok(Json(topic_ops::set_model_effort(&state, id, body.model, body.effort).await?))
}

#[utoipa::path(get, path = "/api/engines", responses((status = 200, body = Vec<EngineView>, description = "each engine with what it can do (resume, fork, compact, background, tasks, forms, statusline, permission_hold, permission_modes, warming, models, effort, session_id, tool_search)")))]
pub async fn engines(State(state): State<AppState>) -> Json<Vec<EngineView>> {
    Json(topic_ops::engines(&state))
}

#[utoipa::path(get, path = "/api/topics/{id}/files", params(("id" = i64, Path), FilesQuery), responses((status = 200, body = Vec<String>), (status = 404)))]
pub async fn files(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<FilesQuery>) -> ServiceResult<Json<Vec<String>>> {
    Ok(Json(topic_ops::files(&state, id, q.q.as_deref().unwrap_or("")).await?))
}
