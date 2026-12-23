use super::{AgentJson, WriteKey, actor, done, write};
use crate::AppState;
use crate::error::AgentError;
use crate::services::agent::{self, AgentItem, ItemOut, Owner};
use crate::services::item_wait::WaitIn;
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
    /// owner `agent` only: the to-do is not due before this date.
    pub not_before: Option<String>,
    /// owner `agent` only: the to-do is due once this item is over.
    pub after_item: Option<i64>,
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
    /// absent keeps, null clears.
    #[serde(default, deserialize_with = "present")]
    pub not_before: Option<Option<String>>,
    /// absent keeps, null clears.
    #[serde(default, deserialize_with = "present")]
    pub after_item: Option<Option<i64>>,
    #[serde(default)]
    pub dry_run: bool,
}

fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OwnerIn {
    /// `person`: rom's Later list; `agent`: a to-do for the topic's sessions.
    pub owner: Owner,
    #[serde(default)]
    pub dry_run: bool,
}

#[utoipa::path(get, path = "/api/agent/items", tag = "agent", operation_id = "agent_items_list", params(ItemsQuery), responses((status = 200, body = Vec<AgentItem>), (status = 400), (status = 409, description = "ambiguous topic name")))]
pub async fn list(State(state): State<AppState>, Query(q): Query<ItemsQuery>) -> Result<Json<Vec<AgentItem>>, AgentError> {
    Ok(Json(agent::item_list(&state, q.topic.as_deref(), q.state.as_deref(), q.kind.as_deref(), q.limit).await?))
}

#[utoipa::path(post, path = "/api/agent/items", tag = "agent", operation_id = "agent_items_create", request_body = CreateItemIn, responses((status = 200, body = ItemOut), (status = 400), (status = 404), (status = 409)))]
pub async fn create(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<CreateItemIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/items", body.dry_run, async {
        let thread_id = crate::services::agent_keys::worker_thread(&state.pool, &key).await?;
        let wait = WaitIn { not_before: body.not_before.clone().map(Some), after_item: body.after_item.map(Some) };
        let out = agent::item_create(&state, &body.topic, &body.kind, &body.text, body.owner, thread_id, &wait, &actor(&key), body.dry_run).await?;
        let Some(item) = &out.item else { return done(&out, String::new(), None) };
        let summary = if out.changed { format!("created {} item {}: {}", item.kind, item.id, item.short) } else { format!("item {} already open", item.id) };
        done(&out, summary, out.id)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/items/{id}/close", tag = "agent", operation_id = "agent_items_close", params(("id" = i64, Path)), request_body = CloseIn, responses((status = 200, body = ItemOut), (status = 403, description = "a La Poste message or an imported TODO line"), (status = 404)))]
pub async fn close(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<CloseIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/items/{id}/close", body.dry_run, async {
        let out = agent::item_close(&state, id, body.note.as_deref(), &actor(&key), body.dry_run).await?;
        let Some(item) = &out.item else { return done(&out, String::new(), None) };
        let summary = if out.changed { format!("closed item {id}: {}", item.short) } else { format!("item {id} was not open") };
        done(&out, summary, out.id)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/items/{id}/reopen", tag = "agent", operation_id = "agent_items_reopen", params(("id" = i64, Path)), request_body = ReopenIn, responses((status = 200, body = ItemOut), (status = 403, description = "a La Poste message or an imported TODO line"), (status = 404), (status = 409)))]
pub async fn reopen(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<ReopenIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/items/{id}/reopen", body.dry_run, async {
        let out = agent::item_reopen(&state, id, &actor(&key), body.dry_run).await?;
        let Some(item) = &out.item else { return done(&out, String::new(), None) };
        let summary = if out.changed { format!("reopened item {id}: {}", item.short) } else { format!("item {id} was already open") };
        done(&out, summary, out.id)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/items/{id}/update", tag = "agent", operation_id = "agent_items_update", params(("id" = i64, Path)), request_body = UpdateItemIn, responses((status = 200, body = ItemOut), (status = 400), (status = 403, description = "a La Poste message or an imported TODO line"), (status = 404), (status = 409, description = "the item is not open, or a partial topic name is ambiguous")))]
pub async fn update(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<UpdateItemIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/items/{id}/update", body.dry_run, async {
        let wait = WaitIn { not_before: body.not_before.clone(), after_item: body.after_item };
        let out = agent::item_update(&state, id, body.text.as_deref(), body.topic.as_deref(), &wait, &actor(&key), body.dry_run).await?;
        let Some(item) = &out.item else { return done(&out, String::new(), None) };
        let summary = if out.changed { format!("updated item {id}: {}", item.short) } else { format!("item {id} already as asked") };
        done(&out, summary, out.id)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/items/{id}/owner", tag = "agent", operation_id = "agent_items_owner", params(("id" = i64, Path)), request_body = OwnerIn, responses((status = 200, body = ItemOut), (status = 400), (status = 403, description = "a La Poste message or an imported TODO line"), (status = 404), (status = 409, description = "the item is not open")))]
pub async fn owner(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<OwnerIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/items/{id}/owner", body.dry_run, async {
        let out = agent::item_owner(&state, id, body.owner, &actor(&key), body.dry_run).await?;
        let Some(item) = &out.item else { return done(&out, String::new(), None) };
        let summary = if out.changed { format!("gave item {id} to the {}: {}", item.owner, item.short) } else { format!("item {id} already for the {}", item.owner) };
        done(&out, summary, out.id)
    })
    .await
}
