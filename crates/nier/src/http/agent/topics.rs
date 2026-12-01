use super::{AgentJson, WriteKey, actor, done, write, yes};
use crate::AppState;
use crate::error::{AgentError, ServiceError};
use crate::services::agent::{self, AgentTopic, TopicOut};
use crate::services::topic_change::{self, Change, ChangeOut};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TopicsQuery {
    pub q: Option<String>,
    pub state: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateIn {
    pub name: String,
    pub kind: String,
    pub state: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameIn {
    pub name: String,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DryRunIn {
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MergeIn {
    pub into: String,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveIn {
    pub area: String,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(get, path = "/api/agent/topics", tag = "agent", operation_id = "agent_topics_list", params(TopicsQuery), responses((status = 200, body = Vec<AgentTopic>), (status = 401), (status = 403)))]
pub async fn list(State(state): State<AppState>, Query(q): Query<TopicsQuery>) -> Result<Json<Vec<AgentTopic>>, AgentError> {
    Ok(Json(agent::topic_list(&state, q.q.as_deref(), q.state.as_deref(), q.limit).await?))
}

#[utoipa::path(get, path = "/api/agent/topics/{reference}", tag = "agent", operation_id = "agent_topics_get", params(("reference" = String, Path, description = "topic id or exact name")), responses((status = 200, body = AgentTopic), (status = 404), (status = 409, description = "ambiguous name, candidates listed")))]
pub async fn get(State(state): State<AppState>, Path(reference): Path<String>) -> Result<Json<AgentTopic>, AgentError> {
    Ok(Json(agent::topic_get(&state, &reference).await?))
}

#[utoipa::path(post, path = "/api/agent/topics", tag = "agent", operation_id = "agent_topics_create", request_body = CreateIn, responses((status = 200, body = TopicOut), (status = 400), (status = 403)))]
pub async fn create(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<CreateIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/topics", false, async {
        let out = agent::topic_create(&state, &body.name, &body.kind, body.state.as_deref()).await?;
        let summary = if out.changed { format!("created topic {} ({})", out.topic.name, out.topic.id) } else { format!("topic {} exists", out.topic.name) };
        done(&out, summary, None)
    })
    .await
}

async fn change(state: &AppState, key: &crate::services::agent_keys::AgentKey, route: &str, reference: &str, dry_run: bool, build: impl AsyncFnOnce(&AppState) -> Result<Change, ServiceError>) -> Result<Json<Value>, AgentError> {
    write(state, key, route, dry_run, async {
        let topic = agent::resolve_topic(state, reference).await?;
        let change = build(state).await?;
        let out: ChangeOut = topic_change::apply(state, topic.id, change, &actor(key), None, dry_run).await?;
        let summary = format!("{} {} ({}): {}", out.action, topic.name, topic.id, out.summary);
        done(&out, summary, out.id)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/topics/{reference}/rename", tag = "agent", operation_id = "agent_topics_rename", params(("reference" = String, Path)), request_body = RenameIn, responses((status = 200, body = ChangeOut), (status = 400), (status = 409)))]
pub async fn rename(State(state): State<AppState>, WriteKey(key): WriteKey, Path(reference): Path<String>, AgentJson(body): AgentJson<RenameIn>) -> Result<Json<Value>, AgentError> {
    change(&state, &key, "POST /api/agent/topics/{reference}/rename", &reference, body.dry_run, async |_| Ok(Change::Rename(body.name.clone()))).await
}

#[utoipa::path(post, path = "/api/agent/topics/{reference}/archive", tag = "agent", operation_id = "agent_topics_archive", params(("reference" = String, Path)), request_body = DryRunIn, responses((status = 200, body = ChangeOut), (status = 404)))]
pub async fn archive(State(state): State<AppState>, WriteKey(key): WriteKey, Path(reference): Path<String>, AgentJson(body): AgentJson<DryRunIn>) -> Result<Json<Value>, AgentError> {
    change(&state, &key, "POST /api/agent/topics/{reference}/archive", &reference, body.dry_run, async |_| Ok(Change::Archive)).await
}

#[utoipa::path(post, path = "/api/agent/topics/{reference}/merge", tag = "agent", operation_id = "agent_topics_merge", params(("reference" = String, Path)), request_body = MergeIn, responses((status = 200, body = ChangeOut), (status = 400), (status = 404), (status = 409, description = "busy worker, name clash or ambiguous name")))]
pub async fn merge(State(state): State<AppState>, WriteKey(key): WriteKey, Path(reference): Path<String>, AgentJson(body): AgentJson<MergeIn>) -> Result<Json<Value>, AgentError> {
    change(&state, &key, "POST /api/agent/topics/{reference}/merge", &reference, body.dry_run, async |s| Ok(Change::MergeInto(agent::resolve_topic(s, &body.into).await?.id))).await
}

#[utoipa::path(post, path = "/api/agent/topics/{reference}/move", tag = "agent", operation_id = "agent_topics_move_under", params(("reference" = String, Path)), request_body = MoveIn, responses((status = 200, body = ChangeOut), (status = 400, description = "target is not an area"), (status = 409)))]
pub async fn move_under(State(state): State<AppState>, WriteKey(key): WriteKey, Path(reference): Path<String>, AgentJson(body): AgentJson<MoveIn>) -> Result<Json<Value>, AgentError> {
    change(&state, &key, "POST /api/agent/topics/{reference}/move", &reference, body.dry_run, async |s| Ok(Change::ThreadOf(agent::resolve_topic(s, &body.area).await?.id))).await
}
