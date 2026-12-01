use super::{AgentJson, WriteKey, done, write, yes};
use crate::AppState;
use crate::error::AgentError;
use crate::services::todo_import::{self, ImportReport};
use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportIn {
    #[serde(default = "yes")]
    pub dry_run: bool,
    #[serde(default)]
    pub map: HashMap<String, String>,
}

#[utoipa::path(post, path = "/api/agent/todo/import", tag = "agent", operation_id = "agent_todo_import", request_body = ImportIn, responses((status = 200, body = ImportReport), (status = 400, description = "bad map key or target")))]
pub async fn import(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<ImportIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/todo/import", body.dry_run, async {
        let report = todo_import::run(&state, body.dry_run, &body.map).await?;
        let summary = format!("todo import: added {}, adopted {}, created {} topic(s), skipped {}", report.added, report.adopted, report.created_topics, report.skipped_other_owner);
        done(&report, summary, None)
    })
    .await
}
