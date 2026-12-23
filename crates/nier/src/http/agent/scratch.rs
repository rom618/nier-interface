use super::{AgentJson, WriteKey, done, write, yes};
use crate::AppState;
use crate::error::AgentError;
use crate::services::low_disk::{self, Limits, Memory, Mode};
use crate::services::scratch_sweep::{self, SweepReport};
use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use serde_json::Value;
use std::time::Instant;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SweepIn {
    #[serde(default = "yes")]
    pub dry_run: bool,
    /// Run one low-disk pass instead of the sweep; the answer is then a LowDiskReport.
    #[serde(default)]
    pub low_disk: bool,
}

#[utoipa::path(post, path = "/api/agent/scratch/sweep", tag = "agent", operation_id = "agent_scratch_sweep", request_body = SweepIn, responses((status = 200, body = SweepReport)))]
pub async fn sweep(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<SweepIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/scratch/sweep", body.dry_run, async {
        if body.low_disk {
            let report = low_disk::pass(&state, Mode::Low, &Limits::PROD, body.dry_run, &mut Memory::new(Instant::now())).await?;
            let summary = format!("low-disk pass removed {} build folder(s), {} bytes, kept {} in use", report.removed, report.freed, report.kept_process);
            return done(&report, summary, None);
        }
        let report = scratch_sweep::run(&state, body.dry_run).await?;
        let summary = format!("scratch sweep removed {} worktree(s) and {} build folder(s), {} bytes, asked about {} worktree(s)", report.worktrees, report.targets, report.bytes, report.asked);
        done(&report, summary, None)
    })
    .await
}
