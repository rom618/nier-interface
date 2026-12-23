use crate::AppState;
use crate::error::AgentError;
use crate::services::usage::{StatsView, UsageView};
use crate::util::time::now_ms;
use axum::Json;
use axum::extract::State;

#[utoipa::path(get, path = "/api/agent/usage", tag = "agent", operation_id = "agent_usage", responses((status = 200, body = UsageView, description = "the same body as GET /api/usage"), (status = 500, description = "the usage source is not reachable")))]
pub async fn usage(State(state): State<AppState>) -> Result<Json<UsageView>, AgentError> {
    Ok(Json(state.usage.usage(&state, now_ms()).await?))
}

#[utoipa::path(get, path = "/api/agent/stats", tag = "agent", operation_id = "agent_stats", responses((status = 200, body = StatsView, description = "the same body as GET /api/stats"), (status = 500, description = "the usage source is not reachable")))]
pub async fn stats(State(state): State<AppState>) -> Result<Json<StatsView>, AgentError> {
    Ok(Json(state.usage.stats(&state, now_ms()).await?))
}
