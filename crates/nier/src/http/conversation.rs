use crate::AppState;
use crate::error::ServiceResult;
use crate::services::commands::{self, CommandOut, CommandView};
use crate::services::conversation::{self, AllHit, EventView, RewindOut, SearchHit};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};

#[derive(Deserialize, IntoParams)]
pub struct PageQuery {
    pub before_seq: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Deserialize, IntoParams)]
pub struct SearchQuery {
    pub q: String,
    pub limit: Option<i64>,
}

#[utoipa::path(get, path = "/api/threads/{id}/events", params(("id" = i64, Path), PageQuery), responses((status = 200, body = Vec<EventView>), (status = 404)))]
pub async fn events(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<PageQuery>) -> ServiceResult<Json<Vec<EventView>>> {
    Ok(Json(conversation::page(&state, id, q.before_seq, q.limit).await?))
}

#[utoipa::path(get, path = "/api/search", params(SearchQuery), responses((status = 200, body = Vec<SearchHit>)))]
pub async fn search(State(state): State<AppState>, Query(q): Query<SearchQuery>) -> ServiceResult<Json<Vec<SearchHit>>> {
    Ok(Json(conversation::search(&state, &q.q, q.limit, None).await?))
}

#[utoipa::path(get, path = "/api/search/all", params(SearchQuery), responses((status = 200, body = Vec<AllHit>, description = "every topic but private ones: topics whose name and goal hold every word, then sessions whose title or first messages hold them, newest first, then messages (word prefixes, by relevance then newest, one per thread and snippet); archived threads and topics included with archived true; under 2 characters answers nothing")))]
pub async fn search_all(State(state): State<AppState>, Query(q): Query<SearchQuery>) -> ServiceResult<Json<Vec<AllHit>>> {
    Ok(Json(conversation::search_all(&state, &q.q, q.limit).await?))
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct MessageIn {
    pub text: String,
    #[serde(default)]
    pub now: Option<bool>,
    #[serde(default)]
    pub client_id: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct BtwIn {
    pub question: String,
}

#[derive(serde::Serialize, ToSchema)]
pub struct BtwOut {
    pub answer: String,
}

#[utoipa::path(post, path = "/api/threads/{id}/btw", params(("id" = i64, Path)), request_body = BtwIn, responses((status = 200, body = BtwOut, description = "a throwaway interactive fork of the session answers; nothing is stored in the conversation and the worker is not touched"), (status = 400), (status = 404), (status = 409, description = "no session yet, or the engine cannot fork a session"), (status = 504, description = "no answer within 120 seconds")))]
pub async fn btw(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<BtwIn>) -> ServiceResult<Json<BtwOut>> {
    Ok(Json(BtwOut { answer: crate::services::side::ask(&state, id, &body.question).await? }))
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct MessageOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overtaken: Vec<i64>,
}

#[utoipa::path(post, path = "/api/threads/{id}/messages", params(("id" = i64, Path)), request_body = MessageIn, responses((status = 200, body = MessageOut, description = "with client_id, a second call with the same id for this thread returns the event already stored instead of sending twice"), (status = 400, description = "empty, over 100000 bytes, or a Nier or blocked slash command"), (status = 404), (status = 409, description = "thread done or paused")))]
pub async fn post_message(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<MessageIn>) -> ServiceResult<Json<MessageOut>> {
    Ok(Json(match crate::services::workers::post_message(&state, id, &body.text, body.now.unwrap_or(false), body.client_id.as_deref()).await? {
        crate::services::workers::Posted::Sent(e, overtaken) => MessageOut { event_id: Some(e.id), held_id: None, overtaken },
        crate::services::workers::Posted::Held(h) => MessageOut { event_id: None, held_id: Some(h), overtaken: Vec::new() },
    }))
}

#[utoipa::path(post, path = "/api/threads/{id}/messages/{event_id}/retry", params(("id" = i64, Path), ("event_id" = i64, Path)), responses((status = 200, description = "{queued}"), (status = 404), (status = 409, description = "only a message that failed can be retried")))]
pub async fn retry_message(State(state): State<AppState>, Path((id, event_id)): Path<(i64, i64)>) -> ServiceResult<Json<serde_json::Value>> {
    crate::services::delivery::retry(&state, id, event_id).await?;
    Ok(Json(serde_json::json!({"queued": true})))
}

#[utoipa::path(delete, path = "/api/threads/{id}/messages/{event_id}", params(("id" = i64, Path), ("event_id" = i64, Path)), responses((status = 200, description = "{withdrawn}"), (status = 404), (status = 409, description = "only a message that failed can be withdrawn")))]
pub async fn withdraw_message(State(state): State<AppState>, Path((id, event_id)): Path<(i64, i64)>) -> ServiceResult<Json<serde_json::Value>> {
    crate::services::delivery::withdraw(&state, id, event_id).await?;
    Ok(Json(serde_json::json!({"withdrawn": true})))
}

#[derive(Deserialize, ToSchema)]
pub struct RewindIn {
    pub event_id: i64,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

fn yes() -> bool {
    true
}

#[utoipa::path(post, path = "/api/threads/{id}/rewind", params(("id" = i64, Path)), request_body = RewindIn, responses((status = 200, body = RewindOut), (status = 404, description = "no such thread or visible user message"), (status = 409, description = "agent working or a prompt is open")))]
pub async fn rewind(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<RewindIn>) -> ServiceResult<Json<RewindOut>> {
    Ok(Json(crate::services::conversation::rewind(&state, id, body.event_id, body.dry_run).await?))
}

#[utoipa::path(post, path = "/api/threads/{id}/resume-full", params(("id" = i64, Path)), responses((status = 202, description = "{resumed}: the worker restarted on the session the last idle swap stopped (full context, no bootstrap)"), (status = 404), (status = 409, description = "the engine cannot resume, no swapped session, cleared or rewound since, thread done or paused, or the agent is working")))]
pub async fn resume_full(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<(axum::http::StatusCode, Json<serde_json::Value>)> {
    crate::services::workers::resume_full(&state, id).await?;
    Ok((axum::http::StatusCode::ACCEPTED, Json(serde_json::json!({"resumed": true}))))
}

#[utoipa::path(post, path = "/api/threads/{id}/background", params(("id" = i64, Path)), responses((status = 200, description = "{backgrounded}"), (status = 404), (status = 409, description = "no worker running, pi, no foreground command, or Claude Code did not move it to the background within about 3 s (it ignores Ctrl+B in a command younger than about 15 s)")))]
pub async fn background(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<serde_json::Value>> {
    crate::services::workers::background(&state, id).await?;
    Ok(Json(serde_json::json!({"backgrounded": true})))
}

#[derive(Deserialize, ToSchema)]
pub struct ReadIn {
    pub seq: Option<i64>,
}

#[utoipa::path(post, path = "/api/threads/{id}/read", params(("id" = i64, Path)), request_body = ReadIn, responses((status = 200, description = "{read_seq}: the thread is read up to this event seq (never moves back); no seq marks everything read"), (status = 404)))]
pub async fn read(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<ReadIn>) -> ServiceResult<Json<serde_json::Value>> {
    let seq = crate::services::conversation::mark_read(&state, id, body.seq).await?;
    Ok(Json(serde_json::json!({"read_seq": seq})))
}

#[utoipa::path(post, path = "/api/threads/{id}/interrupt", params(("id" = i64, Path)), responses((status = 200), (status = 409, description = "no worker running")))]
pub async fn interrupt(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<serde_json::Value>> {
    crate::services::workers::interrupt(&state, id).await?;
    Ok(Json(serde_json::json!({"interrupted": true})))
}

#[derive(Deserialize, ToSchema)]
pub struct CommandIn {
    pub name: String,
    pub arg: Option<String>,
}

#[utoipa::path(get, path = "/api/threads/{id}/commands", params(("id" = i64, Path)), responses((status = 200, body = Vec<CommandView>), (status = 404)))]
pub async fn commands(State(state): State<AppState>, Path(id): Path<i64>) -> ServiceResult<Json<Vec<CommandView>>> {
    Ok(Json(commands::list(&state, id).await?))
}

#[utoipa::path(post, path = "/api/threads/{id}/command", params(("id" = i64, Path)), request_body = CommandIn, responses((status = 200, body = CommandOut), (status = 400, description = "unknown, blocked or client-only command"), (status = 404), (status = 409, description = "agent busy, no worker, or (compact, clear) a form of the thread is open: answer or close the form first")))]
pub async fn command(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<CommandIn>) -> ServiceResult<Json<CommandOut>> {
    Ok(Json(commands::run(&state, id, &body.name, body.arg.as_deref()).await?))
}
