use super::{AgentJson, WriteKey, actor, done, write, yes};
use crate::AppState;
use crate::error::AgentError;
use crate::services::transcript_change::{self, AgentTranscript, TranscriptChangeOut};
use crate::services::transcripts::ScanReport;
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TranscriptsQuery {
    pub topic: Option<String>,
    pub state: Option<String>,
    pub group: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ScanBody {
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachIn {
    pub topic: String,
    #[serde(default)]
    pub thread: Option<String>,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CullIn {
    pub reason: String,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupAttachIn {
    pub group: String,
    pub topic: String,
    #[serde(default)]
    pub thread: Option<String>,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(get, path = "/api/agent/transcripts", tag = "agent", operation_id = "agent_transcripts_list", params(TranscriptsQuery), responses((status = 200, body = Vec<AgentTranscript>), (status = 400), (status = 409, description = "ambiguous topic name")))]
pub async fn list(State(state): State<AppState>, Query(q): Query<TranscriptsQuery>) -> Result<Json<Vec<AgentTranscript>>, AgentError> {
    Ok(Json(transcript_change::list(&state, q.topic.as_deref(), q.state.as_deref(), q.group.as_deref(), q.limit).await?))
}

#[utoipa::path(post, path = "/api/agent/transcripts/scan", tag = "agent", operation_id = "agent_transcripts_scan", request_body = ScanBody, responses((status = 200, body = ScanReport), (status = 400, description = "private paths file missing: the scan refuses to run")))]
pub async fn scan(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<ScanBody>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/transcripts/scan", body.dry_run, async {
        let report = transcript_change::scan(&state, body.dry_run).await?;
        let summary = format!("scan found {}, linked {}, imported {} events", report.found, report.linked, report.imported_events);
        done(&report, summary, None)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/transcripts/{id}/attach", tag = "agent", operation_id = "agent_transcripts_attach", params(("id" = i64, Path)), request_body = AttachIn, responses((status = 200, body = TranscriptChangeOut), (status = 400), (status = 404), (status = 409)))]
pub async fn attach(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<AttachIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/transcripts/{id}/attach", body.dry_run, async {
        let out = transcript_change::attach(&state, &[id], &body.topic, body.thread.as_deref(), &actor(&key), body.dry_run).await?;
        done(&out, format!("attach transcript {id}: {}", out.summary), out.id)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/transcripts/{id}/cull", tag = "agent", operation_id = "agent_transcripts_cull", params(("id" = i64, Path)), request_body = CullIn, responses((status = 200, body = TranscriptChangeOut), (status = 400), (status = 404), (status = 409)))]
pub async fn cull(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<CullIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/transcripts/{id}/cull", body.dry_run, async {
        let out = transcript_change::cull(&state, id, &body.reason, &actor(&key), body.dry_run).await?;
        done(&out, out.summary.clone(), out.id)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/transcripts/groups/attach", tag = "agent", operation_id = "agent_transcripts_groups_attach", request_body = GroupAttachIn, responses((status = 200, body = TranscriptChangeOut), (status = 404, description = "no unsorted session has that start cwd"), (status = 409)))]
pub async fn groups_attach(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<GroupAttachIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/transcripts/groups/attach", body.dry_run, async {
        let out = transcript_change::attach_group(&state, &body.group, &body.topic, body.thread.as_deref(), &actor(&key), body.dry_run).await?;
        done(&out, format!("group {}: {}", body.group, out.summary), out.id)
    })
    .await
}
