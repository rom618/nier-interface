use crate::AppState;
use crate::error::ServiceResult;
use crate::services::topic_change::{self, Change, ChangeOut};
use crate::services::topics::{self, ThreadRow, TopicKind, TopicView};
use axum::Json;
use axum::extract::{Path, State};
use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
pub struct CreateTopic {
    pub name: String,
    pub kind: TopicKind,
    pub parent_topic: Option<i64>,
    pub engine: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct OpenTopic {
    pub name: String,
    #[serde(default)]
    pub create: bool,
}

#[utoipa::path(post, path = "/api/topics/open", request_body = OpenTopic, responses((status = 200, body = topics::OpenOut), (status = 404), (status = 409, description = "ambiguous name; the error lists the candidates")))]
pub async fn open(State(state): State<AppState>, Json(body): Json<OpenTopic>) -> ServiceResult<Json<topics::OpenOut>> {
    Ok(Json(topics::open(&state, &body.name, body.create).await?))
}

#[utoipa::path(get, path = "/api/topics", responses((status = 200, body = Vec<TopicView>), (status = 401)))]
pub async fn list(State(state): State<AppState>) -> ServiceResult<Json<Vec<TopicView>>> {
    Ok(Json(topics::list(&state).await?))
}

#[utoipa::path(post, path = "/api/topics", request_body = CreateTopic, responses((status = 200, body = TopicView), (status = 400, description = "unknown engine"), (status = 409, description = "exists")))]
pub async fn create(State(state): State<AppState>, Json(body): Json<CreateTopic>) -> ServiceResult<Json<TopicView>> {
    Ok(Json(topics::create_with_engine(&state, &body.name, body.kind, body.parent_topic, body.engine.as_deref()).await?))
}

#[utoipa::path(post, path = "/api/threads/{id}/pause", params(("id" = i64, Path)), responses((status = 200, body = ThreadRow), (status = 404), (status = 409, description = "tool running")))]
pub async fn pause(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ThreadRow>> {
    Ok(Json(topics::set_thread_state(&state, id, "paused").await?))
}

#[utoipa::path(post, path = "/api/threads/{id}/done", params(("id" = i64, Path)), responses((status = 200, body = ThreadRow), (status = 404), (status = 409, description = "tool running")))]
pub async fn done(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ThreadRow>> {
    Ok(Json(topics::set_thread_state(&state, id, "done").await?))
}

#[utoipa::path(post, path = "/api/threads/{id}/resume", params(("id" = i64, Path)), responses((status = 200, body = ThreadRow), (status = 404)))]
pub async fn resume(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<ThreadRow>> {
    Ok(Json(topics::set_thread_state(&state, id, "active").await?))
}

#[utoipa::path(post, path = "/api/topics/{id}/archive", params(("id" = i64, Path)), responses((status = 200, body = TopicView), (status = 404), (status = 409)))]
pub async fn archive(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<TopicView>> {
    Ok(Json(topic_change::archive::archive(&state, id).await?))
}

#[utoipa::path(post, path = "/api/topics/{id}/unarchive", params(("id" = i64, Path)), responses((status = 200, body = TopicView), (status = 404)))]
pub async fn unarchive(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<TopicView>> {
    Ok(Json(topic_change::archive::set_topic_archived(&state, id, false).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct KindIn {
    pub kind: TopicKind,
}

#[utoipa::path(post, path = "/api/topics/{id}/kind", params(("id" = i64, Path)), request_body = KindIn, responses((status = 200, body = ChangeOut, description = "applied at once and logged; undo through POST /api/sort/applied/{id}/undo"), (status = 400, description = "the general topic keeps its kind"), (status = 404)))]
pub async fn set_kind(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<KindIn>) -> ServiceResult<Json<ChangeOut>> {
    Ok(Json(topic_change::apply(&state, id, Change::Kind(body.kind.as_str().into()), "rom", None, false).await?))
}
