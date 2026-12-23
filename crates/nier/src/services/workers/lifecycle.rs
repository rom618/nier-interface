use super::projection::{self, DbState};
use crate::AppState;
use crate::db::events as events_q;
use crate::db::workers::{self as q, InsertOutcome};
use crate::db::{now_ms, pending as pending_q, topics as topics_q};
use crate::engine::{EngineError, WorkerHandle, WorkerSpec};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bootstrap::{self, HandoffState, TailItem};
use crate::services::bugs::{self, BugContext, BugKind};
use crate::services::conversation::{self, Append};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use super::*;

pub(super) const TAIL_LEN: i64 = 20;

pub(super) async fn tail_for(state: &AppState, thread_id: i64, after_seq: Option<i64>) -> ServiceResult<(Vec<TailItem>, i64)> {
    let mut rows = match after_seq {
        Some(seq) => events_q::last_visible_after(&state.pool, thread_id, seq, TAIL_LEN).await?,
        None => events_q::last_visible(&state.pool, thread_id, TAIL_LEN).await?,
    };
    let live_rows = rows.len() as i64;
    if after_seq.is_none() && live_rows < TAIL_LEN {
        let mut earlier = events_q::last_of_latest_terminal(&state.pool, thread_id, TAIL_LEN - rows.len() as i64).await?;
        earlier.append(&mut rows);
        rows = earlier;
    }
    let items = rows
        .into_iter()
        .filter_map(|r| {
            let body: Value = serde_json::from_str(&r.body_json).unwrap_or(Value::Null);
            match r.kind.as_str() {
                "user_text" | "assistant_text" => Some(TailItem { role: r.role, text: body.get("text").and_then(Value::as_str).unwrap_or("").to_string() }),
                "tool_call" => Some(TailItem { role: "tool".into(), text: body.get("name").and_then(Value::as_str).unwrap_or("tool").to_string() }),
                _ => None,
            }
        })
        .collect();
    Ok((items, live_rows))
}

pub(super) async fn set_dead(state: &AppState, worker_id: i64) -> ServiceResult<()> {
    projection::project(&state.pool, worker_id, DbState::Dead).await?;
    crate::services::pending::expire_for_worker(state, worker_id).await?;
    crate::services::agent_keys::revoke_for_worker(&state.pool, worker_id).await
}

pub(super) async fn topic_of(state: &AppState, thread_id: i64) -> Option<i64> {
    topics_q::get_thread(&state.pool, thread_id).await.ok().flatten().map(|t| t.topic_id)
}

pub(super) fn log_died(thread_id: i64, worker_id: i64, session: Option<&str>, cause: &str, loud: bool) {
    if loud {
        tracing::error!(target: "applog", component = "workers", thread = thread_id, worker = worker_id, session = session, cause, "worker died");
    } else {
        tracing::warn!(target: "applog", component = "workers", thread = thread_id, worker = worker_id, session = session, cause, "worker died");
    }
}

pub(super) async fn mark_dead(state: &AppState, r: &Running, announce: &str) {
    if let Err(e) = set_dead(state, r.worker_id).await {
        tracing::error!(error = %e, "worker state write failed");
    }
    state.workers.remove(r);
    broadcast_state(state, r.thread_id, announce);
}

pub async fn ensure(state: &AppState, thread_id: i64) -> ServiceResult<Arc<Running>> {
    state.disk.ensure_room()?;
    let (thread, _guard) = loop {
        if !state.workers.wait_not_stopping(thread_id, Duration::from_secs(300)).await {
            return Err(ServiceError::Conflict("worker swap did not finish".into()));
        }
        let guard = state.workers.start_lock.lock().await;
        if state.workers.get(thread_id).is_some_and(|r| r.read(|s| s.stopping)) {
            continue;
        }
        let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
        match thread.state.as_str() {
            "done" => return Err(ServiceError::Conflict("thread is done".into())),
            "paused" => return Err(ServiceError::Conflict("thread is paused".into())),
            _ => {}
        }
        break (thread, guard);
    };
    if let Some(running) = state.workers.get(thread_id) {
        if state.engine.alive(&running.handle).await {
            return Ok(running);
        }
        let loud = running.read(|s| !s.stopping);
        log_died(thread_id, running.worker_id, running.read(|s| s.session_id.clone()).as_deref(), "gone_on_send", loud);
        let context = if loud { Some(died_context(state, running.worker_id, "its tmux session was found gone when a message was sent").await) } else { None };
        mark_dead(state, &running, "dead").await;
        if let Some(context) = context {
            bugs::report_with(state, BugKind::WorkerDied, None, &format!("worker {} of thread {thread_id} is gone", running.worker_id), context).await;
        }
    }
    if let Some(row) = q::live_for_thread(&state.pool, thread_id).await? {
        let handle = WorkerHandle { name: row.tmux_name.clone() };
        if state.engine.alive(&handle).await {
            bugs::report_with(state, BugKind::TwoWorkersOneThread, None, &format!("worker row {} alive but not tracked", row.id), BugContext::default().with("thread_id", thread_id).with("worker_id", row.id)).await;
            return Err(ServiceError::Conflict("a worker for this thread is not tracked".into()));
        }
        set_dead(state, row.id).await?;
    }
    let previous = previous_session(state, &thread).await?;
    let started = start_worker(state, &thread, previous.clone()).await?;
    if let Some(session) = previous
        && started.read(|s| s.session_id.as_deref() == Some(session.as_str()))
    {
        mark_resume(state, thread_id, &session).await;
    }
    Ok(started)
}

pub const RESUME_TEXT: &str = "Resumed the full session";

pub(super) async fn previous_session(state: &AppState, thread: &topics_q::ThreadRow) -> ServiceResult<Option<String>> {
    if !state.engine.has(&thread.engine, "resume") {
        return Ok(None);
    }
    let Some(row) = q::last_with_session(&state.pool, thread.id).await? else { return Ok(None) };
    let Some(session) = row.session_id.clone() else { return Ok(None) };
    let reset_after = events_q::last_reset(&state.pool, thread.id).await?.is_some_and(|(_, ts, _)| ts >= row.started) || events_q::last_move_ts(&state.pool, thread.id).await?.is_some_and(|ts| ts >= row.started);
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let read = state.engine.session_read(&row.engine, &session, std::path::Path::new(&topic.folder)).await;
    let window = read.as_ref().map(|r| crate::engine::context_window(&row.engine, &r.context.model)).unwrap_or(0);
    let choice = crate::services::warming::resume_choice(crate::services::warming::ResumeInput {
        now_ms: now_ms(),
        last_usage_ms: read.as_ref().and_then(|r| r.last_ts),
        last_warm_ok_ms: crate::db::warmups::last_ok_ts_of_session(&state.pool, &session).await?,
        context_tokens: read.as_ref().map(|r| r.context.tokens),
        context_window: window,
        has_resume_cap: true,
        same_engine: row.engine == thread.engine,
        reset_after,
    });
    Ok((choice == crate::services::warming::ResumeChoice::Resume).then_some(session))
}

pub(super) async fn mark_resume(state: &AppState, thread_id: i64, session: &str) {
    let body = json!({"kind": "resume", "text": RESUME_TEXT, "session_id": session});
    if let Err(e) = conversation::append(state, Append { thread_id, kind: "marker", role: "system", body, internal: false, source_uuid: None, ts: None }).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("resume marker write failed: {e}")).await;
    }
}

pub(super) async fn bootstrap_text(state: &AppState, thread: &topics_q::ThreadRow, topic: &topics_q::TopicRow, folder: &std::path::Path) -> ServiceResult<String> {
    let had_previous = q::count_for_thread(&state.pool, thread.id).await? > 0;
    let reset = events_q::last_reset(&state.pool, thread.id).await?;
    let tail_after = reset.as_ref().filter(|(_, _, kind)| kind == "clear").map(|(seq, _, _)| *seq);
    let (tail, live_rows) = tail_for(state, thread.id, tail_after).await?;
    let terminal_end = events_q::latest_terminal_end(&state.pool, thread.id).await?;
    let rewound = reset.as_ref().is_some_and(|(_, _, kind)| kind == "rewind");
    let cut = if rewound { events_q::last_rewind_cut(&state.pool, thread.id).await? } else { None };
    let cleared = reset.as_ref().filter(|(_, _, kind)| kind == "clear");
    let handoff = bootstrap::latest_handoff(folder, thread.id, cut).filter(|h| cleared.is_none_or(|(_, ts, _)| h.modified_ms >= *ts) && terminal_end.is_none_or(|t| h.modified_ms >= t));
    let since = handoff.as_ref().map_or(0, |h| h.modified_ms);
    let moves: Vec<bootstrap::MoveNote> = events_q::moves_since(&state.pool, thread.id, since).await?.iter().map(|b| serde_json::from_str(b).map_err(|e| ServiceError::Internal(format!("move marker unreadable: {e}")))).collect::<Result<_, _>>()?;
    if let Some(h) = &handoff {
        let last_ts = events_q::last_visible_ts(&state.pool, thread.id).await?;
        if !moves.iter().any(|m| m.dir == "in") && bootstrap::is_stale(h.modified_ms, last_ts) {
            let newer = events_q::count_visible_since(&state.pool, thread.id, h.modified_ms).await?;
            if newer > live_rows {
                bugs::report_with(state, BugKind::HandoffStale, None, &format!("handoff {} is older than the last visible event and the bootstrap tail lost {} newer events", h.path.display(), newer - live_rows), BugContext::default().with("thread_id", thread.id)).await;
            }
        }
    } else if had_previous && !tail.is_empty() && !rewound {
        bugs::report_with(state, BugKind::BootstrapNoHandoff, None, &format!("thread {} restarted without a handoff file", thread.id), BugContext::default().with("thread_id", thread.id)).await;
    }
    let handoff_state = match handoff {
        Some(h) => HandoffState::Present { text: h.text },
        None => HandoffState::Missing,
    };
    let block = crate::services::topics::topic_block(state, topic, thread.id, &thread.engine).await?;
    Ok(bootstrap::build_with_moves(&block, &handoff_state, &moves, &tail, state.engine.has(&thread.engine, "tool_search")))
}

pub(super) async fn start_worker(state: &AppState, thread: &topics_q::ThreadRow, resume: Option<String>) -> ServiceResult<Arc<Running>> {
    crate::services::folder_trust::check_worker_start(state, &thread.engine).await?;
    if let Some(session) = &resume {
        match start_worker_inner(state, thread, Some(session.clone())).await {
            Ok(r) => return Ok(r),
            Err(e) => tracing::warn!(error = %e, thread = thread.id, "resume failed, starting cold"),
        }
    }
    start_worker_inner(state, thread, None).await
}

pub(super) const RESTART_BEFORE_READ: &str = "the agent restarted before reading this message; retry it";

pub(super) async fn release_unechoed(state: &AppState, thread_id: i64, resumed: bool) -> ServiceResult<()> {
    let ids = events_q::delivered_unechoed(&state.pool, thread_id, now_ms()).await?;
    for id in ids {
        if resumed {
            crate::services::delivery::publish(state, thread_id, id, "failed", Some(RESTART_BEFORE_READ)).await;
        } else {
            crate::services::delivery::publish(state, thread_id, id, "handed_over", None).await;
        }
    }
    Ok(())
}

pub(super) async fn start_worker_inner(state: &AppState, thread: &topics_q::ThreadRow, resume: Option<String>) -> ServiceResult<Arc<Running>> {
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let folder = std::path::PathBuf::from(&topic.folder);
    crate::services::slots::ensure_slot(state, topic.id).await?;
    release_unechoed(state, thread.id, resume.is_some()).await?;
    let text = match &resume {
        Some(_) => None,
        None => Some(bootstrap_text(state, thread, &topic, &folder).await?),
    };
    let reason = if resume.is_some() { "resume" } else { "cold" };
    let token = new_token();
    let now = now_ms();
    let worker_id = match projection::insert(&state.pool, thread.id, &thread.engine, &token_hash(&token), now).await? {
        InsertOutcome::Inserted(id) => id,
        InsertOutcome::LiveWorkerExists => {
            bugs::report_with(state, BugKind::TwoWorkersOneThread, None, &format!("second worker requested for thread {}", thread.id), BugContext::default().with("thread_id", thread.id)).await;
            return Err(ServiceError::Conflict("thread already has a worker".into()));
        }
    };
    let areas = crate::services::topic_files::Areas::of(&state.config, topic.id, &topic.folder);
    if let Err(e) = crate::services::topic_files::ensure_layout(&areas) {
        tracing::warn!(error = %e, topic = topic.id, "topic layout not created before worker start");
    }
    let repos = crate::services::folder_trust::repos_for_worker(state, &thread.engine).await;
    let scratch = areas.scratch;
    let name = crate::engine::multi::worker_name(&thread.engine, worker_id);
    let spec_had_bootstrap = text.is_some();
    let agent_key = crate::services::agent_keys::create_for_worker(&state.pool, worker_id).await?;
    let (perm_mode, notice) = crate::services::worker_spec::worker_mode(state, &topic, &thread.engine);
    match notice {
        crate::services::worker_spec::Notice::None => {}
        crate::services::worker_spec::Notice::AutoOff => notice_once(state, thread.id, crate::services::worker_spec::AUTO_OFF_NOTICE).await?,
        crate::services::worker_spec::Notice::Unchecked => notice_once(state, thread.id, &crate::services::worker_spec::unchecked_text(state, &thread.engine)).await?,
    }
    let spec = WorkerSpec {
        name: name.clone(),
        cwd: folder,
        model: crate::services::worker_spec::effective_model(state, thread).unwrap_or_default(),
        effort: crate::services::worker_spec::effective_effort(state, thread),
        perm_mode: perm_mode.to_string(),
        env: vec![("NIER_WORKER_TOKEN".into(), token), ("NIER_AGENT_KEY".into(), agent_key)],
        settings_dir: state.config.workers_dir.join(worker_id.to_string()),
        bootstrap: text,
        extra_dirs: std::iter::once(scratch).chain(repos).collect(),
        allow_rules: crate::services::perm_rules::allow_list(state, topic.id).await?,
        resume: resume.map(|session| crate::engine::Resume { session, fork: false }),
        ephemeral: false,
    };
    let handle = match state.engine.start(spec).await {
        Ok(h) => h,
        Err(e) => {
            set_dead(state, worker_id).await?;
            if matches!(e, EngineError::StartBlocked) {
                tracing::warn!(target: "applog", component = "workers", topic = topic.id, thread = thread.id, reason = if reason == "resume" { "no_input_box" } else { "no_transcript" }, "worker start blocked");
                let what = if reason == "resume" { "did not show its input box while resuming its session" } else { "wrote no transcript (trust dialog?)" };
                bugs::report_with(state, BugKind::WorkerStartBlocked, None, &format!("worker {worker_id} of thread {} {what}", thread.id), BugContext::default().with("topic_id", topic.id).with("thread_id", thread.id).with("worker_id", worker_id)).await;
            }
            return Err(ServiceError::Internal(format!("worker did not start: {e}")));
        }
    };
    let rx = state.engine.events(&handle).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
    let running = Running::new(worker_id, thread.id, &thread.engine, handle.clone(), now, false);
    running.apply(WorkerEvent::AwaitBootstrap(spec_had_bootstrap), now);
    if let Err(e) = projection::project(&state.pool, worker_id, DbState::Warm).await {
        let _ = state.engine.stop(&handle).await;
        let _ = set_dead(state, worker_id).await;
        return Err(e.into());
    }
    state.workers.insert(running.clone());
    tracing::info!(target: "applog", component = "workers", topic = topic.id, thread = thread.id, worker = worker_id, engine = thread.engine.as_str(), reason, "worker start");
    save_session(state, &running).await;
    spawn_pump(state.clone(), running.clone(), rx);
    broadcast_state(state, thread.id, "warm");
    Ok(running)
}

pub(super) async fn notice_once(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<()> {
    if !events_q::has_notice(&state.pool, thread_id, text).await? {
        conversation::append(state, Append { thread_id, kind: "notice", role: "system", body: json!({"text": text}), internal: false, source_uuid: None, ts: None }).await?;
    }
    Ok(())
}

pub(super) async fn save_session(state: &AppState, running: &Running) {
    if running.read(|s| s.session_saved) {
        return;
    }
    if let Some(session) = state.engine.session_id(&running.handle).await {
        if projection::session(&state.pool, running.worker_id, &session).await.is_ok() {
            crate::services::transcripts::record_nier_session(state, running.worker_id, &session).await;
            let topic = topic_of(state, running.thread_id).await;
            tracing::info!(target: "applog", component = "workers", topic = topic, thread = running.thread_id, worker = running.worker_id, session = session.as_str(), "worker ready");
            running.apply(WorkerEvent::SessionSaved(session), now_ms());
        }
    }
}

pub async fn resume_full(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    match thread.state.as_str() {
        "done" => return Err(ServiceError::Conflict("thread is done".into())),
        "paused" => return Err(ServiceError::Conflict("thread is paused".into())),
        _ => {}
    }
    if !state.engine.has(&thread.engine, "resume") {
        return Err(ServiceError::Conflict(format!("{} cannot resume a session", thread.engine)));
    }
    let (seq, session) = events_q::latest_swap(&state.pool, thread_id).await?.ok_or_else(|| ServiceError::Conflict("there is no swapped session to resume".into()))?;
    let session = session.ok_or_else(|| ServiceError::Conflict("the swap kept no session id".into()))?;
    if let Some(engine) = q::engine_of_session(&state.pool, &session).await?
        && engine != thread.engine
    {
        return Err(ServiceError::Conflict(format!("the swapped session ran on {engine}, this thread now runs on {}", thread.engine)));
    }
    if events_q::last_reset(&state.pool, thread_id).await?.is_some_and(|(reset, _, _)| reset > seq) {
        return Err(ServiceError::Conflict("the conversation was cleared or rewound after the swap".into()));
    }
    if events_q::last_move_seq(&state.pool, thread_id).await?.is_some_and(|m| m > seq) {
        return Err(ServiceError::Conflict("messages were moved into or out of this conversation after the swap".into()));
    }
    if let Some(running) = state.workers.get(thread_id)
        && busy(state, &running).await
    {
        return Err(ServiceError::Conflict("the agent is working; resume when it is idle".into()));
    }
    if pending_q::count_open_for_thread(&state.pool, thread_id).await? > 0 || state.lanes.busy(thread_id) {
        return Err(ServiceError::Conflict("the agent is working; resume when it is idle".into()));
    }
    let _guard = state.workers.start_lock.lock().await;
    if let Some(running) = state.workers.get(thread_id) {
        if running.read(|s| s.session_id.as_deref() == Some(session.as_str())) {
            return Err(ServiceError::Conflict("the thread already runs that session".into()));
        }
        crate::services::folder_trust::check_worker_start(state, &thread.engine).await?;
        stop_without_handoff(state, &running).await;
    }
    crate::services::folder_trust::check_worker_start(state, &thread.engine).await?;
    start_worker_inner(state, &thread, Some(session)).await.map(|_| ())
}

pub(super) async fn died_context(state: &AppState, worker_id: i64, cause: &str) -> bugs::BugContext {
    let mut context = bugs::BugContext::default().with("cause", cause);
    let Ok(Some(row)) = q::get(&state.pool, worker_id).await else { return context };
    context = context.with("worker_id", row.id).with("thread_id", row.thread_id).with("tmux", &row.tmux_name).with("engine", &row.engine).with("worker_state", &row.state);
    if let Some(session) = &row.session_id {
        context = context.with("session", session);
    }
    if let Ok(Some(thread)) = topics_q::get_thread(&state.pool, row.thread_id).await
        && let Ok(Some(topic)) = topics_q::get_topic(&state.pool, thread.topic_id).await
    {
        context = context.with("topic", format!("{} (id {})", topic.name, topic.id)).with("topic_id", topic.id);
    }
    if let Ok(Some(kind)) = events_q::last_event_kind(&state.pool, row.thread_id).await {
        context = context.with("last_event", kind);
    }
    context
}

pub async fn rebuild(state: &AppState) -> ServiceResult<()> {
    let mut pumps = Vec::new();
    let mut rxs = Vec::new();
    let mut dead = 0usize;
    for row in q::all_live(&state.pool).await? {
        let handle = WorkerHandle { name: row.tmux_name.clone() };
        let thread = topics_q::get_thread(&state.pool, row.thread_id).await?;
        let topic = match &thread {
            Some(t) => topics_q::get_topic(&state.pool, t.topic_id).await?,
            None => None,
        };
        let alive = state.engine.alive(&handle).await;
        let (Some(topic), true) = (topic, alive) else {
            let mid_turn = matches!(events_q::last_event_kind(&state.pool, row.thread_id).await?.as_deref(), Some("user_text" | "tool_call" | "tool_result"));
            let cause = if alive { "its topic no longer exists" } else { "its tmux session was gone when nier restarted" };
            log_died(row.thread_id, row.id, row.session_id.as_deref(), if alive { "topic_gone" } else { "gone_at_restart" }, mid_turn);
            let context = if mid_turn { Some(died_context(state, row.id, cause).await) } else { None };
            if let Err(e) = set_dead(state, row.id).await {
                tracing::warn!(worker = row.id, error = %e, "gone worker not marked dead");
            }
            if let Some(context) = context {
                bugs::report_with(state, BugKind::WorkerDied, None, &format!("worker {} was mid-turn when nier restarted and is gone", row.id), context).await;
            }
            dead += 1;
            continue;
        };
        let cwd = std::path::PathBuf::from(&topic.folder);
        let last_stored = q::last_transcript_uuid(&state.pool, row.thread_id).await?;
        let handle = match state.engine.attach_from(&row.tmux_name, &cwd, row.session_id.as_deref(), last_stored.as_deref()).await {
            Ok(handle) => handle,
            Err(e) => {
                bugs::report_with(state, BugKind::WorkerAttachFailed, None, &format!("worker {} of thread {} was not re-attached: {e}", row.id, row.thread_id), BugContext::default().with("worker_id", row.id).with("thread_id", row.thread_id).with("topic_id", topic.id)).await;
                continue;
            }
        };
        let rx = state.engine.events(&handle).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
        let running = Running::new(row.id, row.thread_id, &row.engine, handle, now_ms(), row.session_id.is_some());
        running.apply(WorkerEvent::SessionRestored(row.session_id.clone()), now_ms());
        state.workers.insert(running.clone());
        if let Err(e) = projection::project(&state.pool, row.id, DbState::Warm).await {
            tracing::warn!(worker = row.id, error = %e, "re-attached worker state not saved");
        }
        pumps.push(running);
        rxs.push(rx);
        broadcast_state(state, row.thread_id, "warm");
    }
    tracing::info!(target: "applog", component = "workers", reattached = pumps.len(), dead, "rebuild");
    for (running, rx) in pumps.into_iter().zip(rxs) {
        spawn_pump(state.clone(), running, rx);
    }
    Ok(())
}
