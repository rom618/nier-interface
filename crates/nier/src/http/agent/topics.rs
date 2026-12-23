use super::{AgentJson, WriteKey, actor, done, write, yes};
use crate::AppState;
use crate::error::{AgentError, ServiceError};
use crate::services::agent::{self, AgentTopic, TopicOut};
use crate::services::conversation::{AllHit, EventView};
use crate::services::topic_files::{FileEntry};
use crate::services::topics::InfoPatch;
use axum::http::header;
use axum::response::{IntoResponse, Response};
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
    pub needs_you: Option<bool>,
    pub limit: Option<usize>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateIn {
    pub name: String,
    pub kind: String,
    pub state: Option<String>,
    pub goal: Option<String>,
    pub engine: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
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
    pub thread_name: Option<String>,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(get, path = "/api/agent/topics", tag = "agent", operation_id = "agent_topics_list", params(TopicsQuery), responses((status = 200, body = Vec<AgentTopic>), (status = 401), (status = 403)))]
pub async fn list(State(state): State<AppState>, Query(q): Query<TopicsQuery>) -> Result<Json<Vec<AgentTopic>>, AgentError> {
    Ok(Json(agent::topic_list(&state, q.q.as_deref(), q.state.as_deref(), q.needs_you, q.limit).await?))
}

#[utoipa::path(get, path = "/api/agent/topics/{reference}", tag = "agent", operation_id = "agent_topics_get", params(("reference" = String, Path, description = "topic id or exact name")), responses((status = 200, body = AgentTopic), (status = 404), (status = 409, description = "ambiguous name, candidates listed")))]
pub async fn get(State(state): State<AppState>, Path(reference): Path<String>) -> Result<Json<AgentTopic>, AgentError> {
    Ok(Json(agent::topic_get(&state, &reference).await?))
}

#[utoipa::path(post, path = "/api/agent/topics", tag = "agent", operation_id = "agent_topics_create", request_body = CreateIn, responses((status = 200, body = TopicOut), (status = 400), (status = 403)))]
pub async fn create(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<CreateIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/topics", body.dry_run, async {
        let out = agent::topic_create(&state, &body.name, &body.kind, body.state.as_deref(), body.goal.as_deref(), body.engine.as_deref(), body.dry_run).await?;
        let summary = match &out.topic {
            Some(t) if out.changed => format!("created topic {} ({})", t.name, t.id),
            Some(t) => format!("topic {} exists", t.name),
            None => format!("would create topic {}", body.name),
        };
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
    change(&state, &key, "POST /api/agent/topics/{reference}/move", &reference, body.dry_run, async |s| Ok(Change::ThreadOf { area: agent::resolve_topic(s, &body.area).await?.id, thread_name: body.thread_name.clone() })).await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveThreadIn {
    pub to: String,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/agent/threads/{id}/move", tag = "agent", operation_id = "agent_threads_move", params(("id" = i64, Path)), request_body = MoveThreadIn, responses((status = 200, body = ChangeOut), (status = 403, description = "a scratch thread, or a thread whose engine runs without command checks"), (status = 404), (status = 409, description = "the thread works or waits for an answer, is the only thread of its topic, or is already there")))]
pub async fn move_thread(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<MoveThreadIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/threads/{id}/move", body.dry_run, async {
        crate::services::agent_threads::check_move(&state, id).await?;
        let to = agent::resolve_topic(&state, &body.to).await?;
        let out: ChangeOut = crate::services::topic_change::thread_ops::move_thread(&state, id, to.id, &actor(&key), body.dry_run).await?;
        let summary = format!("move_thread {id}: {}", out.summary);
        done(&out, summary, out.id)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveEventsIn {
    pub from_event: i64,
    pub to_event: Option<i64>,
    pub to_thread: i64,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/agent/threads/{id}/events/move", tag = "agent", operation_id = "agent_threads_events_move", params(("id" = i64, Path)), request_body = MoveEventsIn, responses((status = 200, body = ChangeOut), (status = 400, description = "from_event and to_event are not a span of that thread, to_thread is that thread, the span holds a clear or rewind, or it would leave the Chat without a message"), (status = 404), (status = 409, description = "a thread of the move works, waits for an answer or receives a message, the target thread is done or its topic archived")))]
pub async fn move_events(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<MoveEventsIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/threads/{id}/events/move", body.dry_run, async {
        let out: ChangeOut = crate::services::move_events::apply(&state, id, body.from_event, body.to_event, body.to_thread, &actor(&key), body.dry_run).await?;
        let summary = format!("move_events {id}: {}", out.summary);
        done(&out, summary, out.id)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameThreadIn {
    pub title: String,
    #[serde(default = "yes")]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/agent/threads/{id}/rename", tag = "agent", operation_id = "agent_threads_rename", params(("id" = i64, Path)), request_body = RenameThreadIn, responses((status = 200, body = ChangeOut), (status = 400, description = "title empty, over 100 characters, or with a slash or newline"), (status = 403, description = "the rename adds or removes the \" (scratch)\" suffix"), (status = 404), (status = 409, description = "another thread of the topic has that title")))]
pub async fn rename_thread(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<RenameThreadIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/threads/{id}/rename", body.dry_run, async {
        crate::services::agent_threads::check_rename(&state, id, &body.title).await?;
        let out: ChangeOut = crate::services::topic_change::thread_ops::rename_thread(&state, id, &body.title, &actor(&key), body.dry_run).await?;
        let summary = format!("rename_thread {id}: {}", out.summary);
        done(&out, summary, out.id)
    })
    .await
}

#[utoipa::path(post, path = "/api/agent/threads/{id}/archive", tag = "agent", operation_id = "agent_threads_archive", params(("id" = i64, Path)), request_body = DryRunIn, responses((status = 200, body = ChangeOut), (status = 404), (status = 409, description = "the thread has a running session")))]
pub async fn archive_thread(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<DryRunIn>) -> Result<Json<Value>, AgentError> {
    thread_archive(&state, &key, "POST /api/agent/threads/{id}/archive", id, true, body.dry_run).await
}

#[utoipa::path(post, path = "/api/agent/threads/{id}/unarchive", tag = "agent", operation_id = "agent_threads_unarchive", params(("id" = i64, Path)), request_body = DryRunIn, responses((status = 200, body = ChangeOut), (status = 404)))]
pub async fn unarchive_thread(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<DryRunIn>) -> Result<Json<Value>, AgentError> {
    thread_archive(&state, &key, "POST /api/agent/threads/{id}/unarchive", id, false, body.dry_run).await
}

#[utoipa::path(get, path = "/api/agent/threads/{id}/worker", tag = "agent", operation_id = "agent_threads_worker", params(("id" = i64, Path)), responses((status = 200, body = crate::services::model::worker::WorkerSnapshot, description = "the entry GET /api/workers gives for that thread; {\"state\": \"cold\"} when no worker runs"), (status = 403, description = "not a worker key, or a thread of another topic"), (status = 404)))]
pub async fn thread_worker(State(state): State<AppState>, axum::Extension(key): axum::Extension<crate::services::agent_keys::AgentKey>, Path(id): Path<i64>) -> Result<Json<Value>, AgentError> {
    let caller = crate::services::agent_keys::worker_thread(&state.pool, &key).await?;
    Ok(Json(crate::services::agent_threads::thread_worker(&state, caller, id).await?))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ThreadCreateIn {
    pub name: String,
    pub engine: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/agent/threads", tag = "agent", operation_id = "agent_threads_create", request_body = ThreadCreateIn, responses((status = 200, body = crate::services::agent_threads::ThreadCreateOut, description = "a thread added to the caller's own topic; its engine is the one given or the topic's default"), (status = 400, description = "the name does not end with \" (scratch)\", is not a valid thread name, the engine is unknown, or the topic is not an area"), (status = 403, description = "not a worker key"), (status = 409, description = "a thread of the topic has that name; not undoable, archive the thread instead")))]
pub async fn thread_create(State(state): State<AppState>, WriteKey(key): WriteKey, AgentJson(body): AgentJson<ThreadCreateIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/threads", body.dry_run, async {
        let caller = crate::services::agent_keys::worker_thread(&state.pool, &key).await?;
        let out = crate::services::agent_threads::thread_create(&state, caller, &body.name, body.engine.as_deref(), body.dry_run).await?;
        let summary = format!("thread {}: {}", out.name, out.plan.join(", "));
        done(&out, summary, None)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ThreadEngineIn {
    pub engine: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[utoipa::path(post, path = "/api/agent/threads/{id}/engine", tag = "agent", operation_id = "agent_threads_engine", params(("id" = i64, Path)), request_body = ThreadEngineIn, responses((status = 200, body = crate::services::agent_threads::ThreadEngineOut, description = "the same change as POST /api/threads/{id}/engine (swap rules, engine marker), then model and effort when given; applies is now, after_turn or next_start"), (status = 400, description = "unknown engine, model or effort outside the target engine's lists, or the caller's own thread"), (status = 403, description = "not a worker key, a thread of another topic, or an engine that runs without command checks (neither permission modes nor a configured guard) on a thread whose name does not end with \" (scratch)\""), (status = 404), (status = 409, description = "the thread is done, its agent is working, waits for an answer or runs a background command; or the engine takes no model or effort")))]
pub async fn thread_engine(State(state): State<AppState>, WriteKey(key): WriteKey, Path(id): Path<i64>, AgentJson(body): AgentJson<ThreadEngineIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/threads/{id}/engine", body.dry_run, async {
        let caller = crate::services::agent_keys::worker_thread(&state.pool, &key).await?;
        let out = crate::services::agent_threads::thread_engine(&state, caller, id, &body.engine, body.model.clone(), body.effort.clone(), body.dry_run).await?;
        let summary = format!("engine of thread {id}: {}", if out.plan.is_empty() { "unchanged".into() } else { out.plan.join(", ") });
        done(&out, summary, None)
    })
    .await
}

async fn thread_archive(state: &AppState, key: &crate::services::agent_keys::AgentKey, route: &str, id: i64, archived: bool, dry_run: bool) -> Result<Json<Value>, AgentError> {
    write(state, key, route, dry_run, async {
        let out: ChangeOut = crate::services::topic_change::thread_ops::archive_thread(state, id, archived, &actor(key), dry_run).await?;
        let summary = format!("{} {id}: {}", out.action, out.summary);
        done(&out, summary, out.id)
    })
    .await
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InfoIn {
    pub goal: Option<String>,
    pub notes: Option<String>,
    pub doc_page: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DirQuery {
    pub dir: String,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RawQuery {
    pub path: String,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EventsQuery {
    pub after: Option<i64>,
    pub limit: Option<usize>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchAllQuery {
    pub q: String,
    pub limit: Option<i64>,
}

#[utoipa::path(get, path = "/api/agent/search", tag = "agent", operation_id = "agent_search", params(SearchAllQuery), responses((status = 200, body = Vec<AllHit>)))]
pub async fn search_all(State(state): State<AppState>, Query(q): Query<SearchAllQuery>) -> Result<Json<Vec<AllHit>>, AgentError> {
    Ok(Json(crate::services::conversation::search_all(&state, &q.q, q.limit).await?))
}

#[utoipa::path(post, path = "/api/agent/topics/{reference}/info", tag = "agent", operation_id = "agent_topics_info", params(("reference" = String, Path)), request_body = InfoIn, responses((status = 200, body = TopicOut), (status = 400, description = "goal over 300 chars or not one line, notes over 20 KB, doc_page not <repo>/topics/...md of a docs repo")))]
pub async fn info(State(state): State<AppState>, WriteKey(key): WriteKey, Path(reference): Path<String>, AgentJson(body): AgentJson<InfoIn>) -> Result<Json<Value>, AgentError> {
    write(&state, &key, "POST /api/agent/topics/{reference}/info", body.dry_run, async {
        let out = agent::topic_info(&state, &reference, InfoPatch { goal: body.goal, notes: body.notes, doc_page: body.doc_page }, body.dry_run).await?;
        let t = out.topic.as_ref().expect("info answers its topic");
        let summary = if out.changed { format!("updated info of {} ({})", t.name, t.id) } else { format!("info of {} unchanged", t.name) };
        done(&out, summary, None)
    })
    .await
}

#[utoipa::path(get, path = "/api/agent/topics/{reference}/folder", tag = "agent", operation_id = "agent_topics_folder", params(("reference" = String, Path), DirQuery), responses((status = 200, body = Vec<FileEntry>), (status = 400, description = "dir is not in or out"), (status = 404)))]
pub async fn folder(State(state): State<AppState>, Path(reference): Path<String>, Query(q): Query<DirQuery>) -> Result<Json<Vec<FileEntry>>, AgentError> {
    Ok(Json(agent::folder_list(&state, &reference, &q.dir).await?))
}

#[utoipa::path(get, path = "/api/agent/topics/{reference}/folder/raw", tag = "agent", operation_id = "agent_topics_folder_raw", params(("reference" = String, Path), RawQuery), responses((status = 200, description = "file bytes, content type by extension (not JSON)"), (status = 400, description = "path outside in/ or out/, or hidden"), (status = 404), (status = 413, description = "over raw_max_bytes")))]
pub async fn folder_raw(State(state): State<AppState>, Path(reference): Path<String>, Query(q): Query<RawQuery>) -> Result<Response, AgentError> {
    let file = agent::folder_raw(&state, &reference, &q.path).await?;
    Ok(([(header::CONTENT_TYPE, file.content_type), (header::CONTENT_DISPOSITION, "inline"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff"), (header::CONTENT_SECURITY_POLICY, "sandbox allow-scripts")], file.bytes).into_response())
}

#[utoipa::path(get, path = "/api/agent/threads/{id}/events", tag = "agent", operation_id = "agent_threads_events", params(("id" = i64, Path), EventsQuery), responses((status = 200, body = Vec<EventView>), (status = 400, description = "after is not an event of that thread"), (status = 404)))]
pub async fn thread_events(State(state): State<AppState>, Path(id): Path<i64>, Query(q): Query<EventsQuery>) -> Result<Json<Vec<EventView>>, AgentError> {
    Ok(Json(agent::thread_events(&state, id, q.after, q.limit).await?))
}
