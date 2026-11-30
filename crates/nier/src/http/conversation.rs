use crate::AppState;
use crate::db::events::SearchHit;
use crate::error::ServiceResult;
use crate::services::conversation::{self, EventView};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use utoipa::IntoParams;

#[derive(Deserialize, IntoParams)]
pub struct PageQuery {
    pub before_seq: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Deserialize, IntoParams)]
pub struct SearchQuery {
    pub q: String,
    pub limit: Option<i64>,
}

#[utoipa::path(get, path = "/api/threads/{id}/events", params(("id" = i64, Path), PageQuery), responses((status = 200, body = Vec<EventView>), (status = 404)))]
pub async fn events(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<PageQuery>) -> ServiceResult<Json<Vec<EventView>>> {
    Ok(Json(conversation::page(&state, id, q.before_seq, q.limit).await?))
}

#[utoipa::path(get, path = "/api/search", params(SearchQuery), responses((status = 200, body = Vec<SearchHit>)))]
pub async fn search(State(state): State<AppState>, Query(q): Query<SearchQuery>) -> ServiceResult<Json<Vec<SearchHit>>> {
    Ok(Json(conversation::search(&state, &q.q, q.limit, None).await?))
}
