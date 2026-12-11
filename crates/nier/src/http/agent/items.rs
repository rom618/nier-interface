use super::{AgentJson, WriteKey, done, preview, write};
use crate::AppState;
use crate::error::AgentError;
use crate::db::items::Owner;
use crate::services::agent::{self, AgentItem, ItemOut};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ItemsQuery {
    pub topic: Option<String>,
    pub state: Option<String>,
    pub kind: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateItemIn {
    pub topic: String,
    pub kind: String,
    pub text: String,
    /// `person`: the user must do or check it (their Later list); `agent`: a to-do for the topic's sessions, shown with its tasks.
    pub owner: Owner,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CloseIn {
    pub note: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReopenIn {
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateItemIn {
    pub text: Option<String>,
    /// topic id or name to move the item to.
    pub topic: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[utoipa::path(get, path = "/api/agent/items", tag = "agent", operation_id = "agent_items_list", params(ItemsQuery), responses((status = 200, body = Vec<AgentItem>), (status = 400), (status = 409, description = "ambiguous topic name")))]
pub async fn list(State(state): State<AppState>, Query(q): Query<ItemsQuery>) -> Result<Json<Vec<AgentItem>>, AgentError> {
    Ok(Json(agent::item_list(&state, q.topic.as_deref(), q.state.as_deref(), q.kind.as_deref(), q.limit).await?))
}

#[utoipa::path(post, path = "/api/agent/items", tag = "agent", operation_id = "agent_items_create", request_body = CreateItemIn, responses((status = 200, body = ItemOut), (status = 400), (status = 404), (status = 409)))]
pub async fn create(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<CreateItemIn>) -> Result<Json<Value>, AgentError> {
    if body.dry_run {
        return preview(format!("add a {} item for the {} to {}", body.kind, body.owner.as_str(), body.topic));
    }
    write(&state, &key, "POST /api/agent/items", false, async {
        let out = agent::item_create(&state, &body.topic, &body.kind, &body.text, body.owner).await?;
        let summary = if out.changed { format!("created {} item {}: {}", out.item.kind, out.item.id, out.item.short) } else { format!("item {} already open", out.item.id) };
        done(&out, summary, None)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/items/{id}/close", tag = "agent", operation_id = "agent_items_close", params(("id" = i64, Path)), request_body = CloseIn, responses((status = 200, body = ItemOut), (status = 403, description = "a La Poste message or an imported TODO line"), (status = 404)))]
pub async fn close(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<CloseIn>) -> Result<Json<Value>, AgentError> {
    if body.dry_run {
        return preview(format!("close item {id}"));
    }
    write(&state, &key, "POST /api/agent/items/{id}/close", false, async {
        let out = agent::item_close(&state, id, body.note.as_deref()).await?;
        let summary = if out.changed { format!("closed item {id}: {}", out.item.short) } else { format!("item {id} was not open") };
        done(&out, summary, None)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/items/{id}/reopen", tag = "agent", operation_id = "agent_items_reopen", params(("id" = i64, Path)), request_body = ReopenIn, responses((status = 200, body = ItemOut), (status = 403, description = "a La Poste message or an imported TODO line"), (status = 404), (status = 409)))]
pub async fn reopen(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<ReopenIn>) -> Result<Json<Value>, AgentError> {
    if body.dry_run {
        return preview(format!("reopen item {id}"));
    }
    write(&state, &key, "POST /api/agent/items/{id}/reopen", false, async {
        let out = agent::item_reopen(&state, id).await?;
        let summary = if out.changed { format!("reopened item {id}: {}", out.item.short) } else { format!("item {id} was already open") };
        done(&out, summary, None)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/items/{id}/update", tag = "agent", operation_id = "agent_items_update", params(("id" = i64, Path)), request_body = UpdateItemIn, responses((status = 200, body = ItemOut), (status = 400), (status = 403, description = "a La Poste message or an imported TODO line"), (status = 404), (status = 409, description = "the item is not open, or a partial topic name is ambiguous")))]
pub async fn update(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<UpdateItemIn>) -> Result<Json<Value>, AgentError> {
    if body.dry_run {
        return preview(format!("update item {id}"));
    }
    write(&state, &key, "POST /api/agent/items/{id}/update", false, async {
        let out = agent::item_update(&state, id, body.text.as_deref(), body.topic.as_deref()).await?;
        let summary = if out.changed { format!("updated item {id}: {}", out.item.short) } else { format!("item {id} already as asked") };
        done(&out, summary, None)
    })
    .await
}
