use crate::AppState;
use crate::db::events as events_q;
use crate::db::workers::{self as q};
use crate::db::now_ms;
use crate::services::bugs::{self, BugKind};
use std::time::Duration;
use super::*;

pub(super) const COMPACT_TIMEOUT_MS: i64 = 10 * 60_000;

#[derive(Debug, Default, PartialEq)]
pub struct SweepReport {
    pub died: usize,
    pub orphans: usize,
    pub stuck: usize,
    pub undelivered: usize,
    pub swapped: usize,
}

pub async fn sweep_once(state: &AppState, now: i64) -> SweepReport {
    let mut report = SweepReport::default();
    let disk_full = state.disk.is_full();
    for running in state.workers.all() {
        if running.status.lock().unwrap().stopping {
            continue;
        }
        if !state.engine.alive(&running.handle).await {
            let was_warm = q::get(&state.pool, running.worker_id).await.ok().flatten().is_some_and(|w| w.state == "warm");
            let context = if was_warm { Some(died_context(state, running.worker_id, "its tmux session was gone at the periodic liveness check").await) } else { None };
            mark_dead(state, &running).await;
            if let Some(context) = context {
                bugs::report_with(state, BugKind::WorkerDied, None, &format!("worker {} of thread {} is gone", running.worker_id, running.thread_id), context).await;
            }
            report.died += 1;
            continue;
        }
        let waiting_on_user = crate::db::pending::count_open_for_thread(&state.pool, running.thread_id).await.unwrap_or(0) > 0;
        let stuck = {
            let mut s = running.status.lock().unwrap();
            if waiting_on_user {
                s.last_growth = now;
            }
            let stuck = !disk_full && !waiting_on_user && s.working && !s.stuck_reported && now - s.last_growth >= state.config.stuck_secs * 1000;
            if stuck {
                s.stuck_reported = true;
            }
            stuck
        };
        if stuck {
            bugs::report(state, BugKind::WorkerStuck, None, &format!("thread {} works without transcript growth", running.thread_id)).await;
            report.stuck += 1;
        }
        let compact_stuck = {
            let mut s = running.status.lock().unwrap();
            let stuck = s.compacting_since.is_some_and(|since| now - since >= COMPACT_TIMEOUT_MS);
            if stuck {
                s.compacting_since = None;
            }
            stuck
        };
        if compact_stuck {
            bugs::report(state, BugKind::CompactNoBoundary, None, &format!("thread {} asked for /compact and no compact boundary came", running.thread_id)).await;
        }
        let cutoff = now - state.config.undelivered_secs * 1000;
        let tool_holds = {
            let s = running.status.lock().unwrap();
            !s.open_tools.is_empty() || s.tools_idle_since >= cutoff
        };
        if !disk_full && !tool_holds && events_q::count_missing_echo(&state.pool, running.thread_id, cutoff).await.unwrap_or(0) > 0 {
            bugs::report(state, BugKind::MessageNotDelivered, None, &format!("a message of thread {} has no echo in the transcript", running.thread_id)).await;
            report.undelivered += 1;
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
        let idle = now - running.status.lock().unwrap().last_activity >= crate::services::warming::swap_after_ms(context, state.config.idle_swap_secs);
        if !idle {
            continue;
        }
        match swap(state, &running).await {
            Ok(()) => {
                report.swapped += 1;
                mark_swap(state, &running).await;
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
