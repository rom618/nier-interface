use crate::AppState;
use crate::db::events as events_q;
use crate::db::{now_ms, pending as pending_q, topics as topics_q};
use crate::engine::{InputBox, Key};
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::{self, Append};
use crate::services::delivery::{Job, enqueue};
use serde_json::json;
use std::time::Duration;
use super::*;

pub(super) const CTRL_B_READY_MS: i64 = 15_000;

pub fn can(state: &AppState, running: &Running, capability: &str) -> bool {
    state.engine.has(&running.engine, capability)
}

pub fn turn_active(running: &Running) -> bool {
    running.read(|s| s.working || s.turn_open || s.catching_up())
}

pub async fn interrupt(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let running = state.workers.get(thread_id).ok_or_else(|| ServiceError::Conflict("no worker is running".into()))?;
    if running.read(|s| s.awaiting_bootstrap) {
        let last = events_q::max_id(&state.pool, thread_id).await?.unwrap_or(0);
        running.apply(WorkerEvent::BootstrapInterrupted(last), now_ms());
    }
    let seen = running.read(|s| s.working.then_some(s.last_activity));
    state.engine.interrupt(&running.handle).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
    if let Some(seen) = seen {
        let (state, worker_id) = (state.clone(), running.worker_id);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(state.config.background_wait_ms)).await;
            enqueue(&state, thread_id, Job::Settle { worker_id, seen });
        });
    }
    Ok(())
}

pub async fn settle_interrupt(state: &AppState, thread_id: i64, worker_id: i64, seen: i64) {
    let Some(running) = state.workers.get(thread_id).filter(|r| r.worker_id == worker_id) else { return };
    if !running.read(|s| s.working && !s.stopping && s.last_activity == seen) {
        return;
    }
    let mut returned = None;
    match state.engine.input_box(&running.handle).await {
        InputBox::Text(text) if text.is_empty() => {}
        InputBox::Text(text) => {
            let Ok(sent) = events_q::last_sent_text(&state.pool, thread_id).await else { return };
            let shown = InputBox::Text(text.clone());
            let message = sent.filter(|(_, sent)| repair::plan_for(&shown, sent) == repair::Plan::Enter);
            if message.is_none() {
                let held = running.read(|s| s.hold_through.is_some());
                let Ok(bootstrap) = events_q::last_internal_text(&state.pool, thread_id).await else { return };
                if !held || !bootstrap.is_some_and(|b| repair::plan_for(&shown, &b) == repair::Plan::Enter) {
                    return;
                }
            }
            let presses = 2 * text.lines().count() as u16;
            if let Err(e) = state.engine.press(&running.handle, Key::ClearInput(presses)).await {
                tracing::warn!(error = %e, thread_id, "input box not cleared after an interrupt");
                return;
            }
            if !box_empties(state, &running).await {
                return;
            }
            returned = message.map(|(id, _)| id);
        }
        InputBox::Hidden | InputBox::Dialog | InputBox::Unreadable | InputBox::Busy => return,
    }
    if !running.read(|s| s.working && s.last_activity == seen) {
        return;
    }
    running.apply(WorkerEvent::InterruptSettled, now_ms());
    if let Some(id) = returned {
        conversation::publish(state, thread_id, id, "failed", Some(conversation::WHY_INTERRUPTED_BEFORE_READ)).await;
    }
    broadcast_state(state, thread_id, "warm");
    crate::services::workers::activity::publish(state, &running).await;
    on_turn_end(state, &running);
}

async fn box_empties(state: &AppState, running: &Running) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        if state.engine.input_box(&running.handle).await == InputBox::Text(String::new()) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub async fn dialog_shown(state: &AppState, thread_id: i64) -> bool {
    match state.workers.get(thread_id) {
        Some(running) => state.engine.input_box(&running.handle).await == InputBox::Dialog,
        None => false,
    }
}

pub async fn dialog_text(state: &AppState, thread_id: i64) -> ServiceResult<Option<String>> {
    match state.workers.get(thread_id) {
        Some(running) => state.engine.dialog_text(&running.handle).await.map_err(|e| ServiceError::Internal(e.to_string())),
        None => Ok(None),
    }
}

pub async fn dismiss_dialog(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let Some(running) = state.workers.get(thread_id) else {
        return Ok(());
    };
    if state.engine.input_box(&running.handle).await != InputBox::Dialog {
        return Ok(());
    }
    state.engine.press(&running.handle, Key::Escape).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        if state.engine.input_box(&running.handle).await != InputBox::Dialog {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err(ServiceError::Conflict("the question is still open in the agent's terminal".into()));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub async fn background(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let running = state.workers.get(thread_id).ok_or_else(|| ServiceError::Conflict("no worker is running".into()))?;
    if !can(state, &running, "background") {
        return Err(ServiceError::Conflict(format!("{} has no background commands", running.engine)));
    }
    let (before, oldest) = running.read(|s| (s.bg_confirmed, s.fg_bash.values().min().copied()));
    let Some(oldest) = oldest else {
        return Err(ServiceError::Conflict("no command is running in the foreground".into()));
    };
    let press = || async { state.engine.press(&running.handle, Key::CtrlB).await.map_err(|e| ServiceError::Internal(e.to_string())) };
    press().await?;
    if wait_backgrounded(state, &running, before).await {
        return Ok(());
    }
    if now_ms() - oldest >= CTRL_B_READY_MS {
        press().await?;
        if wait_backgrounded(state, &running, before).await {
            return Ok(());
        }
    }
    Err(ServiceError::Conflict("Claude Code accepts Ctrl+B only after the command has run a few seconds; try again".into()))
}

pub fn background_for_message(state: &AppState, thread_id: i64) {
    let Some(running) = state.workers.get(thread_id) else { return };
    if !can(state, &running, "background") {
        return;
    }
    let (ids, oldest) = running.read(|s| (s.fg_bash.keys().cloned().collect::<Vec<_>>(), s.fg_bash.values().min().copied()));
    let Some(oldest) = oldest else { return };
    let state = state.clone();
    tokio::spawn(async move {
        let wait = (oldest + CTRL_B_READY_MS - now_ms()).max(0) as u64;
        tokio::time::sleep(Duration::from_millis(wait)).await;
        for _ in 0..3 {
            let still = state.workers.get(thread_id).is_some_and(|r| r.read(|s| ids.iter().any(|id| s.fg_bash.contains_key(id))));
            if !still || background(&state, thread_id).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

pub(super) async fn wait_backgrounded(state: &AppState, running: &Running, before: u64) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_millis(state.config.background_wait_ms);
    loop {
        if running.read(|s| s.bg_confirmed) > before {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub(super) async fn stop_without_handoff(state: &AppState, running: &Running) {
    running.apply(WorkerEvent::StopBegin, now_ms());
    let _ = state.engine.stop(&running.handle).await;
    mark_dead(state, running, "cold").await;
    tracing::info!(target: "applog", component = "workers", thread = running.thread_id, worker = running.worker_id, reason = "no_handoff", "worker stop");
}

pub async fn restart_after_rewind(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let _guard = state.workers.start_lock.lock().await;
    if let Some(running) = state.workers.get(thread_id) {
        stop_without_handoff(state, &running).await;
    }
    if matches!(thread.state.as_str(), "done" | "paused") {
        return Ok(());
    }
    start_worker(state, &thread, None).await.map(|_| ())
}

pub(super) fn is_busy(running: &Running) -> bool {
    running.read(|s| s.working || !s.open_tools.is_empty() || s.stopping || s.bg_shells.iter().any(|b| b.ended.is_none()))
}

pub(super) async fn background_agents_run(state: &AppState, running: &Running) -> bool {
    let session = running.read(|s| s.session_id.clone());
    let Some(session) = session.filter(|_| can(state, running, "background")) else { return false };
    let Ok(Some(thread)) = topics_q::get_thread(&state.pool, running.thread_id).await else { return false };
    let Ok(Some(topic)) = topics_q::get_topic(&state.pool, thread.topic_id).await else { return false };
    crate::engine::claude_code::subagents::list(&state.config.claude_projects_dir, std::path::Path::new(&topic.folder), &session).iter().any(|a| a.background && a.state == "running")
}

pub async fn busy(state: &AppState, running: &Running) -> bool {
    is_busy(running) || background_agents_run(state, running).await
}

pub async fn compact(state: &AppState, thread_id: i64, focus: Option<&str>) -> ServiceResult<()> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let running = state.workers.get(thread_id).ok_or_else(|| ServiceError::Conflict("no worker is running; there is nothing to compact".into()))?;
    if !can(state, &running, "compact") {
        return Err(ServiceError::Conflict(format!("{} cannot compact a conversation", running.engine)));
    }
    if busy(state, &running).await || pending_q::count_open_for_thread(&state.pool, thread_id).await? > 0 {
        return Err(ServiceError::Conflict("the agent is working; run /compact when it is idle".into()));
    }
    if let Some(why) = running.apply(WorkerEvent::CompactRequested, now_ms()).refused {
        return Err(ServiceError::Conflict(why.into()));
    }
    let text = match focus.map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => format!("/compact {f}"),
        None => "/compact".to_string(),
    };
    if let Err(e) = running.enter(state.engine.as_ref(), &text).await {
        running.apply(WorkerEvent::CompactFailed, now_ms());
        return Err(ServiceError::Internal(format!("compact not sent: {e}")));
    }
    Ok(())
}

pub async fn clear_context(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    clear_context_with(state, thread_id, "Context cleared").await
}

pub async fn clear_context_with(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<()> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let running_busy = match state.workers.get(thread_id) {
        Some(r) => busy(state, &r).await,
        None => false,
    };
    if running_busy || pending_q::count_open_for_thread(&state.pool, thread_id).await? > 0 {
        return Err(ServiceError::Conflict("the agent is working; run /clear when it is idle".into()));
    }
    conversation::append(state, Append { thread_id, kind: "marker", role: "system", body: json!({"kind": "clear", "text": text}), internal: false, source_uuid: None, ts: None }).await?;
    let _guard = state.workers.start_lock.lock().await;
    if let Some(running) = state.workers.get(thread_id) {
        stop_without_handoff(state, &running).await;
    }
    Ok(())
}

pub(super) async fn chat_thread_is_quiet(state: &AppState, thread_id: i64, now: i64) -> ServiceResult<bool> {
    if let Some(r) = state.workers.get(thread_id)
        && busy(state, &r).await
    {
        return Ok(false);
    }
    if state.lanes.busy(thread_id) {
        return Ok(false);
    }
    if pending_q::count_open_for_thread(&state.pool, thread_id).await? > 0 || !crate::db::held::list(&state.pool, thread_id).await?.is_empty() {
        return Ok(false);
    }
    let Some(last) = events_q::last_visible_ts(&state.pool, thread_id).await? else { return Ok(false) };
    if now - last < state.config.chat_idle_clear_secs * 1000 {
        return Ok(false);
    }
    Ok(events_q::last_reset(&state.pool, thread_id).await?.is_none_or(|(_, ts, _)| ts < last))
}

pub async fn clear_quiet_chat(state: &AppState, now: i64) -> usize {
    if state.config.chat_idle_clear_secs <= 0 {
        return 0;
    }
    let Ok(Some(topic)) = topics_q::chat_topic(&state.pool).await else { return 0 };
    let Ok(threads) = topics_q::threads_of_topic(&state.pool, topic.id).await else { return 0 };
    let mut cleared = 0;
    for thread in threads {
        if !matches!(chat_thread_is_quiet(state, thread.id, now).await, Ok(true)) {
            continue;
        }
        match clear_context_with(state, thread.id, "Context cleared after an hour of quiet").await {
            Ok(()) => {
                tracing::info!(thread_id = thread.id, "chat context cleared after a quiet hour");
                cleared += 1;
            }
            Err(ServiceError::Conflict(_)) => {}
            Err(e) => tracing::warn!(error = %e, thread_id = thread.id, "chat idle clear failed"),
        }
    }
    cleared
}

pub async fn restart_resume(state: &AppState, thread_id: i64) -> ServiceResult<Restart> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let Some(running) = state.workers.get(thread_id) else { return Ok(Restart::NoWorker) };
    let waiting = pending_q::count_open_for_thread(&state.pool, thread_id).await? > 0;
    if busy(state, &running).await || waiting {
        running.apply(WorkerEvent::RestartWanted(true), now_ms());
        return Ok(Restart::AfterTurn);
    }
    running.apply(WorkerEvent::RestartWanted(false), now_ms());
    let session = running.read(|s| s.session_id.clone());
    match session {
        Some(session) if running.engine == thread.engine && can(state, &running, "resume") => {
            let _guard = state.workers.start_lock.lock().await;
            if state.workers.get(thread_id).is_none_or(|r| r.worker_id != running.worker_id) {
                return Ok(Restart::Now);
            }
            let restarts = !matches!(thread.state.as_str(), "done" | "paused");
            if restarts {
                crate::services::folder_trust::check_worker_start(state, &thread.engine).await?;
            }
            stop_without_handoff(state, &running).await;
            if restarts {
                start_worker(state, &thread, Some(session)).await?;
            }
        }
        _ => match swap(state, &running).await {
            Ok(_) => {}
            Err(SwapError::Busy(_)) => {
                running.apply(WorkerEvent::RestartWanted(true), now_ms());
                return Ok(Restart::AfterTurn);
            }
            Err(SwapError::Failed(e)) => return Err(e),
        },
    }
    Ok(Restart::Now)
}
