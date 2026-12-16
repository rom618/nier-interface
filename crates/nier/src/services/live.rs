use crate::AppState;
use crate::db::{events as events_q, pending as pending_q, topics::ThreadRow};
use crate::error::ServiceResult;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

pub async fn thread_live(state: &AppState, thread: &ThreadRow) -> ServiceResult<&'static str> {
    match thread.state.as_str() {
        "done" => return Ok("done"),
        "paused" => return Ok("paused"),
        _ => {}
    }
    if pending_q::count_open_for_thread(&state.pool, thread.id).await? > 0 || crate::services::items::blocking_open(state, thread.id).await? {
        return Ok("blocked_on_you");
    }
    if state.workers.get(thread.id).is_some_and(|r| r.status.lock().unwrap().working) {
        return Ok("working");
    }
    if events_q::last_text_kind(&state.pool, thread.id).await?.as_deref() == Some("assistant_text") {
        return Ok("your_turn");
    }
    Ok("idle")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct WorkerMeta {
    pub model_id: String,
    pub model_name: String,
    pub effort: String,
    pub ctx_used: i64,
    pub ctx_size: i64,
    pub ctx_pct: f64,
    pub cache_warm: bool,
    pub cache_expires_at: Option<i64>,
    #[serde(default)]
    pub cache_until: Option<i64>,
    #[serde(default)]
    pub warm_until: Option<i64>,
    #[serde(default = "status_source")]
    pub source: String,
}

fn status_source() -> String {
    "status".into()
}

pub fn estimate_meta(engine: &str, model: &str, effort: &str, ctx_used: i64, ctx_window: Option<i64>) -> WorkerMeta {
    let ctx_size = ctx_window.unwrap_or_else(|| crate::engine::context_window(engine, model));
    WorkerMeta {
        model_id: model.to_string(),
        model_name: model.to_string(),
        effort: effort.to_string(),
        ctx_used,
        ctx_size,
        ctx_pct: (ctx_used as f64 * 100.0 / ctx_size as f64).round(),
        cache_warm: false,
        cache_expires_at: None,
        cache_until: None,
        warm_until: None,
        source: "estimate".into(),
    }
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct WorkerSnapshot {
    pub state: String,
    pub turn: bool,
    pub meta: WorkerMeta,
    pub hold: bool,
}

pub async fn main_context(state: &AppState, running: &crate::services::workers::Running) -> Option<crate::engine::ContextRead> {
    if !crate::engine::profile_of(&running.engine).is_some_and(|p| p.reads_context) {
        return None;
    }
    let thread = crate::db::topics::get_thread(&state.pool, running.thread_id).await.ok()??;
    let topic = crate::db::topics::get_topic(&state.pool, thread.topic_id).await.ok()??;
    state.engine.context(&running.handle, std::path::Path::new(&topic.folder)).await
}

pub fn tokens_of(running: &crate::services::workers::Running, read: Option<&crate::engine::ContextRead>) -> i64 {
    match read {
        Some(read) => read.tokens,
        None => running.status.lock().unwrap().context_tokens,
    }
}

pub async fn context_tokens(state: &AppState, running: &crate::services::workers::Running) -> i64 {
    tokens_of(running, main_context(state, running).await.as_ref())
}

pub fn with_context_read(mut meta: WorkerMeta, read: Option<&crate::engine::ContextRead>) -> WorkerMeta {
    if let Some(read) = read
        && meta.ctx_size > 0
        && read.tokens > 0
    {
        meta.ctx_used = read.tokens;
        meta.ctx_pct = (read.tokens as f64 * 100.0 / meta.ctx_size as f64).round();
    }
    meta
}

pub async fn meta_of(state: &AppState, running: &crate::services::workers::Running) -> WorkerMeta {
    let (known, last_model, ctx, ctx_window) = {
        let s = running.status.lock().unwrap();
        (s.meta.clone(), s.last_model.clone(), s.context_tokens, s.ctx_window)
    };
    if let Some(m) = known {
        return with_context_read(m, main_context(state, running).await.as_ref());
    }
    let read = main_context(state, running).await;
    let (last_model, ctx) = match read {
        Some(r) => (Some(r.model).filter(|m| !m.is_empty()).or(last_model), r.tokens),
        None => (last_model, ctx),
    };
    let (mut model, mut effort) = (state.config.default_model.clone(), state.config.default_effort.clone());
    if let Ok(Some(thread)) = crate::db::topics::get_thread(&state.pool, running.thread_id).await {
        model = crate::services::topic_ops::effective_model(state, &thread).unwrap_or_default();
        effort = crate::services::topic_ops::effective_effort(state, &thread).unwrap_or_default();
    }
    let model = match last_model {
        Some(id) if model.contains("[1m]") && !id.contains("[1m]") => format!("{id}[1m]"),
        Some(id) => id,
        None => model,
    };
    let mut meta = estimate_meta(&running.engine, &model, &effort, ctx, ctx_window);
    let guards = crate::services::warming::guards_ok(state, crate::db::now_ms());
    let mut s = running.status.lock().unwrap();
    crate::services::warming::apply_estimate_cache(&s, &mut meta, guards, ctx);
    s.estimate_cache = (meta.cache_until, meta.warm_until);
    meta
}

pub async fn snapshot(state: &AppState) -> ServiceResult<BTreeMap<i64, WorkerSnapshot>> {
    let mut out = BTreeMap::new();
    for running in state.workers.all() {
        let (working, stopping) = {
            let s = running.status.lock().unwrap();
            (s.working, s.stopping)
        };
        let label = if stopping { "stopping" } else if working { "working" } else { "warm" };
        let turn = events_q::unread_reply(&state.pool, running.thread_id).await?;
        let meta = meta_of(state, &running).await;
        out.insert(running.thread_id, WorkerSnapshot { state: label.into(), turn, meta, hold: crate::services::held::engine_holds(state, &running.engine) });
    }
    Ok(out)
}
