use crate::AppState;
use crate::error::ServiceResult;
use crate::services::previews;
use crate::services::topic_files::{self, FileEntry, Saved};
use crate::services::topics::{self, InfoPatch, TopicView};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};

#[derive(Deserialize, IntoParams)]
pub struct DirQuery {
    pub dir: String,
}

#[derive(Deserialize, IntoParams)]
pub struct RawQuery {
    pub path: String,
}

#[derive(Deserialize, IntoParams)]
pub struct UploadQuery {
    #[serde(default)]
    pub replace: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct OpenIn {
    pub path: String,
}

#[utoipa::path(get, path = "/api/topics/{id}/folder", params(("id" = i64, Path), DirQuery), responses((status = 200, body = Vec<FileEntry>, description = "dir is in, out, pending, work, scratch-out or outputs (out and scratch-out together); each entry says backed_up"), (status = 400, description = "bad dir"), (status = 404)))]
pub async fn list(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<DirQuery>) -> ServiceResult<Json<Vec<FileEntry>>> {
    Ok(Json(topic_files::list(&state, id, &q.dir).await?))
}

#[utoipa::path(get, path = "/api/topics/{id}/folder/raw", params(("id" = i64, Path), RawQuery), responses((status = 200, description = "file bytes, content type by extension, inline, sandboxed", content_type = "application/octet-stream"), (status = 400, description = "path outside the topic or hidden"), (status = 404), (status = 413, description = "over raw_max_bytes")))]
pub async fn raw(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<RawQuery>) -> ServiceResult<Response> {
    let file = topic_files::read_raw(&state, id, &q.path).await?;
    Ok((
        [
            (header::CONTENT_TYPE, file.content_type),
            (header::CONTENT_DISPOSITION, "inline"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "sandbox allow-scripts"),
        ],
        file.bytes,
    )
        .into_response())
}

#[derive(Deserialize, ToSchema)]
pub struct PreviewIn {
    pub path: String,
}

#[derive(Serialize, ToSchema)]
pub struct PreviewOut {
    pub url: String,
}

#[utoipa::path(post, path = "/api/topics/{id}/folder/preview", params(("id" = i64, Path)), request_body = PreviewIn, responses((status = 200, body = PreviewOut, description = "url is /preview/<token>: valid 60 s and for one load; allowed to a read-only person (it reads)"), (status = 400, description = "path outside the topic or hidden"), (status = 404), (status = 413, description = "over raw_max_bytes")))]
pub async fn preview(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<PreviewIn>) -> ServiceResult<Json<PreviewOut>> {
    Ok(Json(PreviewOut { url: previews::mint(&state, id, &body.path).await? }))
}

#[utoipa::path(get, path = "/preview/{token}", params(("token" = String, Path)), responses((status = 200, description = "the file bytes once, content type by extension, Content-Security-Policy sandbox allow-scripts, no auth: the token is the credential"), (status = 404, description = "unknown, used or expired token")))]
pub async fn preview_page(State(state): State<AppState>, Path(token): Path<String>) -> ServiceResult<Response> {
    let file = state.previews.take(&token, std::time::Instant::now()).ok_or(crate::error::ServiceError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, file.content_type),
            (header::CONTENT_DISPOSITION, "inline"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "sandbox allow-scripts"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        file.bytes,
    )
        .into_response())
}

#[utoipa::path(put, path = "/api/topics/{id}/folder/in/{name}", params(("id" = i64, Path), ("name" = String, Path), UploadQuery), request_body(content = Vec<u8>, content_type = "application/octet-stream"), responses((status = 201, body = Saved), (status = 400, description = "bad name"), (status = 404), (status = 409, description = "exists"), (status = 413)))]
pub async fn upload(State(state): State<AppState>, Path((id, name)): Path<(i64, String)>, Query(q): Query<UploadQuery>, body: Bytes) -> ServiceResult<(axum::http::StatusCode, Json<Saved>)> {
    Ok((axum::http::StatusCode::CREATED, Json(topic_files::save_upload(&state, id, &name, &body, q.replace).await?)))
}

#[utoipa::path(post, path = "/api/topics/{id}/folder/open", params(("id" = i64, Path)), request_body = OpenIn, responses((status = 200, description = "{opened: true}"), (status = 400), (status = 404), (status = 409, description = "no display")))]
pub async fn open(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<OpenIn>) -> ServiceResult<Json<Value>> {
    topic_files::open_on_host(&state, id, &body.path).await?;
    Ok(Json(json!({"opened": true})))
}

#[utoipa::path(patch, path = "/api/topics/{id}", params(("id" = i64, Path)), request_body = InfoPatch, responses((status = 200, body = TopicView), (status = 400, description = "goal over 300 chars, notes over 20 KB, bad doc_page"), (status = 404)))]
pub async fn patch(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<InfoPatch>) -> ServiceResult<Json<TopicView>> {
    Ok(Json(topics::set_info(&state, id, body).await?))
}
