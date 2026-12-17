use super::{AgentJson, WriteKey, done, write, yes};
use crate::AppState;
use crate::error::AgentError;
use crate::services::scratch_sweep::{self, SweepReport};
use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use serde_json::Value;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SweepIn {
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/agent/scratch/sweep", tag = "agent", operation_id = "agent_scratch_sweep", request_body = SweepIn, responses((status = 200, body = SweepReport)))]
pub async fn sweep(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<SweepIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/scratch/sweep", body.dry_run, async {
        let report = scratch_sweep::run(&state, body.dry_run).await?;
        let summary = format!("scratch sweep removed {} worktree(s) and {} build folder(s), {} bytes", report.worktrees, report.targets, report.bytes);
        done(&report, summary, None)
    })
    .await
}
