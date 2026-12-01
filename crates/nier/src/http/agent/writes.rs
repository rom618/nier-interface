use crate::AppState;
use crate::db::agent::WriteRow;
use crate::error::{AgentError, ServiceResult};
use crate::services::agent_log;
use axum::Json;
use axum::extract::{Query, State};
use serde::Deserialize;
use utoipa::IntoParams;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WritesQuery {
    pub limit: Option<i64>,
}

#[utoipa::path(get, path = "/api/agent/writes", tag = "agent", operation_id = "agent_writes_list", params(WritesQuery), responses((status = 200, body = Vec<WriteRow>)))]
pub async fn list(State(state): State<AppState>, Query(q): Query<WritesQuery>) -> Result<Json<Vec<WriteRow>>, AgentError> {
    Ok(Json(agent_log::list(&state, q.limit).await?))
}

#[utoipa::path(get, path = "/api/agent-writes", params(WritesQuery), responses((status = 200, body = Vec<WriteRow>)))]
pub async fn web_list(State(state): State<AppState>, Query(q): Query<WritesQuery>) -> ServiceResult<Json<Vec<WriteRow>>> {
    Ok(Json(agent_log::list(&state, q.limit).await?))
}
