use crate::AppState;
use crate::services::stream::StreamMsg;
use super::*;

pub fn set_meta(state: &AppState, thread_id: i64, worker_id: i64, meta: crate::services::live::WorkerMeta, context_tokens: i64) {
    let Some(running) = state.workers.get(thread_id).filter(|r| r.worker_id == worker_id) else { return };
    let guards = crate::services::warming::guards_ok(state, crate::db::now_ms());
    let changed = {
        let mut s = running.status.lock().unwrap();
        let mut meta = meta;
        crate::services::warming::apply_cache_view(&s, &mut meta, guards, context_tokens);
        let changed = s.meta.as_ref() != Some(&meta);
        s.meta = Some(meta.clone());
        changed.then_some(meta)
    };
    if let Some(meta) = changed {
        state.bus.send(StreamMsg::WorkerMeta { thread_id, meta });
    }
}

pub async fn refresh_cache_view(state: &AppState, running: &Running, guards: bool) {
    let ctx = crate::services::live::context_tokens(state, running).await;
    let changed = {
        let mut s = running.status.lock().unwrap();
        match s.meta.clone() {
            Some(mut meta) => {
                crate::services::warming::apply_cache_view(&s, &mut meta, guards, ctx);
                let changed = s.meta.as_ref() != Some(&meta);
                s.meta = Some(meta.clone());
                changed.then_some(Some(meta))
            }
            None => {
                let mut probe = crate::services::live::estimate_meta(&running.engine, "", "", 0, None);
                crate::services::warming::apply_estimate_cache(&s, &mut probe, guards, ctx);
                (s.estimate_cache != (probe.cache_until, probe.warm_until)).then_some(None)
            }
        }
    };
    let meta = match changed {
        None => return,
        Some(Some(meta)) => meta,
        Some(None) => crate::services::live::meta_of(state, running).await,
    };
    state.bus.send(StreamMsg::WorkerMeta { thread_id: running.thread_id, meta });
}

pub fn on_turn_end(state: &AppState, running: &Running) {
    let (restart, holds) = {
        let mut s = running.status.lock().unwrap();
        (std::mem::take(&mut s.restart_pending), crate::services::held::engine_holds(state, &running.engine))
    };
    if restart {
        crate::services::delivery::enqueue(state, running.thread_id, crate::services::delivery::Job::Restart);
    }
    if holds {
        crate::services::delivery::enqueue(state, running.thread_id, crate::services::delivery::Job::Flush);
    }
    running.status.lock().unwrap().turn_open = false;
}
