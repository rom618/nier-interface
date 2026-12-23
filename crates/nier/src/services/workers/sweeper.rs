use crate::AppState;
use crate::db::workers::{self as q};
use crate::db::now_ms;
use crate::services::bugs::{self, BugContext, BugKind};
use std::time::Duration;
use super::*;


#[derive(Debug, Default, PartialEq)]
pub struct SweepReport {
    pub died: usize,
    pub orphans: usize,
    pub stuck: usize,
    pub undelivered: usize,
    pub repaired: usize,
    pub swapped: usize,
}

pub async fn sweep_once(state: &AppState, now: i64) -> SweepReport {
    let mut report = SweepReport::default();
    let disk_full = state.disk.is_full();
    for running in state.workers.all() {
        if running.read(|s| s.stopping) {
            continue;
        }
        if !state.engine.alive(&running.handle).await {
            log_died(running.thread_id, running.worker_id, running.read(|s| s.session_id.clone()).as_deref(), "gone_at_check", true);
            let context = died_context(state, running.worker_id, "its tmux session was gone at the periodic liveness check").await;
            mark_dead(state, &running, "dead").await;
            bugs::report_with(state, BugKind::WorkerDied, None, &format!("worker {} of thread {} is gone", running.worker_id, running.thread_id), context).await;
            report.died += 1;
            continue;
        }
        let waiting_on_user = crate::db::pending::count_open_for_thread(&state.pool, running.thread_id).await.unwrap_or(0) > 0;
        let waiting = waiting_on_user || crate::services::warming::no_service(state, &running.engine, now);
        let tick = running.apply(WorkerEvent::SweepTick { waiting, disk_full, stuck_secs: state.config.stuck_secs }, now);
        if tick.stuck {
            bugs::report_with(state, BugKind::WorkerStuck, None, &format!("thread {} works without transcript growth", running.thread_id), BugContext::default().with("thread_id", running.thread_id).with("worker_id", running.worker_id)).await;
            report.stuck += 1;
        }
        if tick.compact_timeout {
            bugs::report_with(state, BugKind::CompactNoBoundary, None, &format!("thread {} asked for /compact and no compact boundary came", running.thread_id), BugContext::default().with("thread_id", running.thread_id).with("worker_id", running.worker_id)).await;
        }
        let cutoff = now - state.config.undelivered_secs * 1000;
        let tool_holds = running.read(|s| s.catching_up() || !s.open_tools.is_empty() || s.tools_idle_since >= cutoff || (s.working && !s.stuck_reported && s.turn_open_in_transcript()));
        if !disk_full && !tool_holds {
            let repairs = super::repair::repair_thread(state, &running, now, cutoff).await;
            report.repaired += repairs.repaired;
            report.undelivered += repairs.red;
        }
    }
    crate::services::held::sweep(state, now).await;
    if let Err(e) = crate::services::agent_keys::revoke_orphan_worker_keys(&state.pool).await {
        tracing::warn!(error = %e, "worker keys without a live worker were not revoked");
    }
    let live = q::all_live(&state.pool).await.unwrap_or_default();
    for name in state.engine.live_names().await {
        if !live.iter().any(|w| w.tmux_name == name) && !state.workers.is_side(&name) {
            bugs::report(state, BugKind::WorkerOrphan, None, &format!("tmux session {name} has no worker row")).await;
            let _ = state.engine.kill(&name).await;
            report.orphans += 1;
        }
    }
    for running in state.workers.all() {
        let context = crate::services::live::context_tokens(state, &running).await;
        let idle = now - running.read(|s| s.last_activity) >= crate::services::warming::swap_after_ms(context, state.config.idle_swap_secs);
        if !idle || crate::services::warming::no_service(state, &running.engine, now) {
            continue;
        }
        match swap::swap_idle(state, &running).await {
            Ok(summary) => {
                report.swapped += 1;
                mark_swap(state, &running, summary).await;
            }
            Err(SwapError::Failed(e)) => tracing::warn!(error = %e, thread_id = running.thread_id, "idle swap failed"),
            Err(_) => {}
        }
    }
    clear_quiet_chat(state, now).await;
    report
}

pub fn spawn_sweeper(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        tick.tick().await;
        loop {
            tick.tick().await;
            sweep_once(&state, now_ms()).await;
        }
    })
}
