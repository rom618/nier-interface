use super::{AgentJson, WriteKey, actor, done, write, yes};
use crate::AppState;
use crate::db::sort::RunRow;
use crate::error::AgentError;
use crate::services::sort::{self, AcceptOut, Edits, ProposalView};
use crate::services::topic_change::{self, AppliedView, UndoOut};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ProposalsQuery {
    pub state: Option<String>,
    pub run: Option<i64>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AppliedQuery {
    pub limit: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposeIn {
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AcceptIn {
    pub action: Option<String>,
    pub target: Option<String>,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RefuseIn {
    pub reason: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UndoIn {
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(get, path = "/api/agent/sort/runs", tag = "agent", operation_id = "agent_sort_runs", responses((status = 200, body = Vec<RunRow>)))]
pub async fn runs(State(state): State<AppState>) -> Result<Json<Vec<RunRow>>, AgentError> {
    Ok(Json(sort::runs(&state).await?))
}

#[utoipa::path(get, path = "/api/agent/sort/proposals", tag = "agent", operation_id = "agent_sort_proposals", params(ProposalsQuery), responses((status = 200, body = Vec<ProposalView>)))]
pub async fn proposals(State(state): State<AppState>, Query(q): Query<ProposalsQuery>) -> Result<Json<Vec<ProposalView>>, AgentError> {
    Ok(Json(sort::list_filtered(&state, q.state.as_deref(), q.run).await?))
}

#[utoipa::path(get, path = "/api/agent/sort/applied", tag = "agent", operation_id = "agent_sort_applied", params(AppliedQuery), responses((status = 200, body = Vec<AppliedView>)))]
pub async fn applied(State(state): State<AppState>, Query(q): Query<AppliedQuery>) -> Result<Json<Vec<AppliedView>>, AgentError> {
    Ok(Json(topic_change::list_applied(&state, q.limit).await?))
}

#[utoipa::path(post, path = "/api/agent/sort/propose", tag = "agent", operation_id = "agent_sort_propose", request_body = ProposeIn, responses((status = 200, description = "dry run: {dry_run, inputs}; real: {dry_run, run}"), (status = 409, description = "a run is still running")))]
pub async fn propose(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<ProposeIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/sort/propose", body.dry_run, async {
        if body.dry_run {
            let inputs = sort::input_count(&state).await?;
            return done(&json!({"dry_run": true, "inputs": inputs, "hint": "nothing started; send dry_run false to start a sort run over these topics"}), format!("sort dry run over {inputs} topics"), None);
        }
        let run = sort::propose(&state).await?;
        let summary = format!("started sort run {} over {} topics", run.id, run.folders);
        done(&json!({"dry_run": false, "run": run, "hint": "poll GET /api/agent/sort/runs until the run is done, then read GET /api/agent/sort/proposals?state=pending"}), summary, None)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/sort/sessions/propose", tag = "agent", operation_id = "agent_sort_sessions_propose", request_body = ProposeIn, responses((status = 200, description = "dry run: {dry_run, inputs}; real: {dry_run, run}"), (status = 400, description = "no unsorted sessions"), (status = 409, description = "a run is still running")))]
pub async fn propose_sessions(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<ProposeIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/sort/sessions/propose", body.dry_run, async {
        if body.dry_run {
            let inputs = crate::services::sort_sessions::input_count(&state).await?;
            return done(&json!({"dry_run": true, "inputs": inputs, "hint": "nothing started; send dry_run false to start a sort run over these session groups"}), format!("session sort dry run over {inputs} groups"), None);
        }
        let run = crate::services::sort_sessions::propose_sessions(&state).await?;
        let summary = format!("started session sort run {} over {} groups", run.id, run.folders);
        done(&json!({"dry_run": false, "run": run, "hint": "poll GET /api/agent/sort/runs until the run is done, then read GET /api/agent/sort/proposals?state=pending"}), summary, None)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AcceptAllAgentIn {
    pub run_id: Option<i64>,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/agent/sort/accept-all", tag = "agent", operation_id = "agent_sort_accept_all", request_body = AcceptAllAgentIn, responses((status = 200, body = Vec<sort::AcceptAllLine>)))]
pub async fn accept_all(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<AcceptAllAgentIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/sort/accept-all", body.dry_run, async {
        let lines = sort::accept_all(&state, body.run_id, &actor(&key), body.dry_run).await?;
        let applied = lines.iter().filter(|l| l.result.starts_with("applied")).count();
        done(&lines, format!("accept-all applied {applied} of {} proposals", lines.len()), None)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/sort/proposals/{id}/accept", tag = "agent", operation_id = "agent_sort_accept", params(("id" = i64, Path)), request_body = AcceptIn, responses((status = 200, body = AcceptOut), (status = 400), (status = 404), (status = 409)))]
pub async fn accept(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<AcceptIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/sort/proposals/{id}/accept", body.dry_run, async {
        let out = sort::accept_as(&state, id, Edits { action: body.action.clone(), target: body.target.clone() }, &actor(&key), body.dry_run).await?;
        let summary = format!("accepted proposal {id}: {} {}", out.change.action, out.change.summary);
        let applied = out.change.id;
        done(&out, summary, applied)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/sort/proposals/{id}/refuse", tag = "agent", operation_id = "agent_sort_refuse", params(("id" = i64, Path)), request_body = RefuseIn, responses((status = 200, body = ProposalView), (status = 404), (status = 409)))]
pub async fn refuse(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<RefuseIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/sort/proposals/{id}/refuse", body.dry_run, async {
        let out = sort::refuse_with(&state, id, body.reason.as_deref(), body.dry_run).await?;
        if body.dry_run {
            let plan = format!("refuse proposal {id}: {} {}", out.proposal.action, out.proposal.target.as_deref().unwrap_or(&out.topic));
            let hint = "nothing changed yet; send dry_run false to apply";
            return done(&json!({"dry_run": true, "changed": false, "plan": [plan], "hint": hint, "proposal": out}), String::new(), None);
        }
        done(&out, format!("refused proposal {id}"), None)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/undo/{id}", tag = "agent", operation_id = "agent_sort_undo", params(("id" = i64, Path, description = "sort_applied id from a change answer or GET /api/agent/sort/applied")), request_body = UndoIn, responses((status = 200, body = UndoOut), (status = 404), (status = 409, description = "a later change depends on it, or it was undone")))]
pub async fn undo(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<UndoIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/undo/{id}", body.dry_run, async {
        let out = topic_change::undo(&state, id, body.dry_run).await?;
        done(&out, format!("undid change {id}"), None)
    })
    .await
}
