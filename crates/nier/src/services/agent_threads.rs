use crate::AppState;
use crate::db::topics as tq;
use crate::error::{ServiceError, ServiceResult};
use crate::services::topics::{self, TopicKind};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Serialize, ToSchema)]
pub struct ThreadEngineOut {
    pub dry_run: bool,
    pub changed: bool,
    pub thread_id: i64,
    pub engine: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// now, after_turn or next_start; null on a dry run
    pub applies: Option<String>,
    pub auto: bool,
    pub plan: Vec<String>,
}

pub async fn thread_engine(state: &AppState, caller_thread: Option<i64>, thread_id: i64, engine: &str, model: Option<String>, effort: Option<String>, dry_run: bool) -> ServiceResult<ThreadEngineOut> {
    use crate::services::topic_ops;
    let Some(caller_id) = caller_thread else {
        return Err(ServiceError::Forbidden("only a Nier worker's own key (NIER_AGENT_KEY) changes a thread's engine, and only in its own topic".into()));
    };
    let target = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let caller = tq::get_thread(&state.pool, caller_id).await?.ok_or(ServiceError::NotFound)?;
    if target.topic_id != caller.topic_id {
        return Err(ServiceError::Forbidden(format!("thread {thread_id} is not in your topic; only threads of your own topic")));
    }
    if target.id == caller.id {
        return Err(ServiceError::BadRequest("that is your own thread: changing its engine would replace you in the middle of your turn; use another thread of your topic".into()));
    }
    if !topic_ops::is_engine(engine) {
        return Err(ServiceError::BadRequest(format!("engine must be one of {}", topic_ops::engine_ids().join(", "))));
    }
    topic_ops::check_offered(&state.config, engine)?;
    if !target.title.ends_with(SCRATCH_SUFFIX) && !engine_checks_commands(state, engine) {
        return Err(ServiceError::Forbidden(format!("switching a thread to {} runs it without command checks; only the person does that", topic_ops::engine_label(engine))));
    }
    if target.state == "done" {
        return Err(ServiceError::Conflict("thread is done".into()));
    }
    topic_ops::check_model_effort(state, engine, &model.clone().map(Some), &effort.clone().map(Some)).await?;
    let mut plan = Vec::new();
    if target.engine != engine {
        plan.push(format!("engine {} \u{2192} {}", topic_ops::engine_label(&target.engine), topic_ops::engine_label(engine)));
    }
    if let Some(m) = model.as_ref().filter(|m| target.model.as_ref() != Some(m)) {
        plan.push(format!("model {} \u{2192} {m}", target.model.as_deref().unwrap_or("default")));
    }
    if let Some(e) = effort.as_ref().filter(|e| target.effort.as_ref() != Some(e)) {
        plan.push(format!("effort {} \u{2192} {e}", target.effort.as_deref().unwrap_or("default")));
    }
    let auto = !state.engine.has(engine, "permission_modes");
    if dry_run {
        return Ok(ThreadEngineOut { dry_run: true, changed: false, thread_id, engine: engine.to_string(), model: model.or(target.model), effort: effort.or(target.effort), applies: None, auto, plan });
    }
    let switched = topic_ops::set_engine(state, thread_id, engine).await?;
    let mut applies = switched.applies;
    if model.is_some() || effort.is_some() {
        let set = topic_ops::set_model_effort(state, thread_id, model.map(Some), effort.map(Some)).await?;
        if set.applies != "next_start" {
            applies = set.applies;
        }
    }
    let now = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(ThreadEngineOut { dry_run: false, changed: !plan.is_empty(), thread_id, engine: now.engine, model: now.model, effort: now.effort, applies: Some(applies), auto: switched.auto, plan })
}

pub async fn thread_worker(state: &AppState, caller_thread: Option<i64>, thread_id: i64) -> ServiceResult<serde_json::Value> {
    let Some(caller_id) = caller_thread else {
        return Err(ServiceError::Forbidden("only a Nier worker's own key (NIER_AGENT_KEY) reads a thread's worker, and only in its own topic".into()));
    };
    let target = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let caller = tq::get_thread(&state.pool, caller_id).await?.ok_or(ServiceError::NotFound)?;
    if target.topic_id != caller.topic_id {
        return Err(ServiceError::Forbidden(format!("thread {thread_id} is not in your topic; only threads of your own topic")));
    }
    match state.workers.get(thread_id) {
        Some(running) => serde_json::to_value(crate::services::workers::live::snapshot_of(state, &running).await?).map_err(|e| ServiceError::Internal(e.to_string())),
        None => Ok(serde_json::json!({"state": "cold"})),
    }
}

pub fn engine_checks_commands(state: &AppState, engine: &str) -> bool {
    state.engine.has(engine, "permission_modes") || crate::engine::profile_of(engine).is_some_and(|p| (p.guarded)(&state.config))
}

pub async fn check_rename(state: &AppState, thread_id: i64, title: &str) -> ServiceResult<()> {
    let thread = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if thread.title.ends_with(SCRATCH_SUFFIX) != title.trim().ends_with(SCRATCH_SUFFIX) {
        return Err(ServiceError::Forbidden(format!("an agent neither adds nor removes the \"{SCRATCH_SUFFIX}\" suffix of a thread; only the person does that")));
    }
    Ok(())
}

pub async fn check_move(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let thread = tq::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if thread.title.ends_with(SCRATCH_SUFFIX) || !engine_checks_commands(state, &thread.engine) {
        return Err(ServiceError::Forbidden("an agent does not move a scratch thread or a thread whose engine runs without command checks; only the person does that".into()));
    }
    Ok(())
}

pub const SCRATCH_SUFFIX: &str = " (scratch)";

#[derive(Debug, Serialize, ToSchema)]
pub struct ThreadCreateOut {
    pub dry_run: bool,
    pub changed: bool,
    pub thread_id: Option<i64>,
    pub topic_id: i64,
    pub name: String,
    pub engine: String,
    pub plan: Vec<String>,
}

pub async fn thread_create(state: &AppState, caller_thread: Option<i64>, name: &str, engine: Option<&str>, dry_run: bool) -> ServiceResult<ThreadCreateOut> {
    let Some(caller_id) = caller_thread else {
        return Err(ServiceError::Forbidden("only a Nier worker's own key (NIER_AGENT_KEY) adds a thread, and only to its own topic".into()));
    };
    let name = topics::valid_name(name)?;
    if !name.ends_with(SCRATCH_SUFFIX) {
        return Err(ServiceError::BadRequest(format!("the name must end with \"{SCRATCH_SUFFIX}\": agents only add scratch threads")));
    }
    let caller = tq::get_thread(&state.pool, caller_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = tq::get_topic(&state.pool, caller.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let engine = engine.unwrap_or(&topic.default_engine).to_string();
    if dry_run {
        if !crate::services::topic_ops::is_engine(&engine) {
            return Err(ServiceError::BadRequest(format!("unknown engine {engine}")));
        }
        crate::services::topic_ops::check_offered(&state.config, &engine)?;
        if topic.kind != TopicKind::Area.as_str() {
            return Err(ServiceError::BadRequest("threads are added to area topics only".into()));
        }
        if tq::threads_of_topic(&state.pool, topic.id).await?.iter().any(|t| t.title == name) {
            return Err(ServiceError::Conflict("thread exists".into()));
        }
        return Ok(ThreadCreateOut { dry_run: true, changed: false, thread_id: None, topic_id: topic.id, plan: vec![format!("add the thread {name} to {} on {}", topic.name, crate::services::topic_ops::engine_label(&engine))], name, engine });
    }
    topics::create_with_engine(state, &name, TopicKind::Area, Some(topic.id), Some(&engine)).await?;
    let created = tq::threads_of_topic(&state.pool, topic.id).await?.into_iter().find(|t| t.title == name).ok_or(ServiceError::NotFound)?;
    Ok(ThreadCreateOut { dry_run: false, changed: true, thread_id: Some(created.id), topic_id: topic.id, plan: vec![format!("added the thread {name} to {}", topic.name)], name: created.title, engine: created.engine })
}
