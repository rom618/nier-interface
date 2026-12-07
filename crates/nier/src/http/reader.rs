use crate::AppState;
use crate::error::ServiceResult;
use crate::services::reader::{self, CommitView, PageView, RefreshOut, RepoIndex, RepoInfo, SearchHit};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use utoipa::IntoParams;

#[derive(Deserialize, IntoParams)]
pub struct PageQuery {
    pub path: String,
}

#[derive(Deserialize, IntoParams)]
pub struct SearchQuery {
    pub q: String,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> ServiceResult<T> + Send + 'static) -> ServiceResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| crate::error::ServiceError::Internal(e.to_string()))?
}

#[utoipa::path(get, path = "/api/reader/repos", responses((status = 200, body = Vec<RepoInfo>, description = "the configured repos (NIER_READER_REPOS) with their kind, briques or docs")))]
pub async fn repos(State(state): State<AppState>) -> Json<Vec<RepoInfo>> {
    Json(reader::list_repos(&state.config))
}

#[utoipa::path(get, path = "/api/reader/{repo}/index", params(("repo" = String, Path)), responses((status = 200, body = RepoIndex, description = "briques: one section per category, one entry per brique with its pages; docs: section topics with front matter summary and status"), (status = 404, description = "repo not in the allow-list or missing")))]
pub async fn index(State(state): State<AppState>, Path(repo): Path<String>) -> ServiceResult<Json<RepoIndex>> {
    let cfg = state.config.clone();
    Ok(Json(blocking(move || reader::index(&cfg, &repo)).await?))
}

#[utoipa::path(get, path = "/api/reader/{repo}/page", params(("repo" = String, Path), PageQuery), responses((status = 200, body = PageView, description = "a .md page without its front matter; in a briques repo <id>/brique.yaml is the brique overview"), (status = 400, description = "path outside the repo, hidden, or a link leaving the root"), (status = 404, description = "not found or not a .md file"), (status = 413, description = "over 1 MB")))]
pub async fn page(State(state): State<AppState>, Path(repo): Path<String>, Query(q): Query<PageQuery>) -> ServiceResult<Json<PageView>> {
    let cfg = state.config.clone();
    Ok(Json(blocking(move || reader::page(&cfg, &repo, &q.path)).await?))
}

#[utoipa::path(get, path = "/api/reader/{repo}/search", params(("repo" = String, Path), SearchQuery), responses((status = 200, body = Vec<SearchHit>, description = "file name, title and full-text matches, best first, at most 50, plus brique label and description in a briques repo; under 2 characters answers nothing"), (status = 404)))]
pub async fn search(State(state): State<AppState>, Path(repo): Path<String>, Query(q): Query<SearchQuery>) -> ServiceResult<Json<Vec<SearchHit>>> {
    let cfg = state.config.clone();
    Ok(Json(blocking(move || reader::search(&cfg, &repo, &q.q)).await?))
}

#[utoipa::path(get, path = "/api/reader/{repo}/log", params(("repo" = String, Path)), responses((status = 200, body = Vec<CommitView>, description = "the last 10 commits, newest first; empty when the folder is not a git repo and for a briques repo"), (status = 404)))]
pub async fn log(State(state): State<AppState>, Path(repo): Path<String>) -> ServiceResult<Json<Vec<CommitView>>> {
    Ok(Json(reader::log(&state.config, &repo).await?))
}

#[utoipa::path(post, path = "/api/reader/{repo}/refresh", params(("repo" = String, Path)), responses((status = 200, body = RefreshOut, description = "git pull --ff-only with a 20 s timeout, nothing for a briques repo; a failure is reported in the body, never as an error status"), (status = 404)))]
pub async fn refresh(State(state): State<AppState>, Path(repo): Path<String>) -> ServiceResult<Json<RefreshOut>> {
    Ok(Json(reader::refresh(&state.config, &repo).await?))
}
