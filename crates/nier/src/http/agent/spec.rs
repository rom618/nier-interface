use crate::services::agent_spec;
use axum::Json;
use serde_json::Value;

#[utoipa::path(get, path = "/api/agent", tag = "agent", operation_id = "agent_spec_get", responses((status = 200, description = "this spec: the agent routes, workflows and notes per route")))]
pub async fn get() -> Json<Value> {
    Json(agent_spec::spec_value())
}
