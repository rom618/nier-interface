use crate::AppState;
use crate::services::stream::StreamMsg;
use super::*;

pub fn set_meta(state: &AppState, thread_id: i64, worker_id: i64, meta: crate::services::live::WorkerMeta, context_tokens: i64) {
    let Some(running) = state.workers.get(thread_id).filter(|r| r.worker_id == worker_id) else { return };
    let guards = crate::services::warming::guards_ok(state, crate::db::now_ms());
    let changed = running.apply(WorkerEvent::MetaSet { meta, guards, context_tokens }, crate::db::now_ms()).meta_changed;
    if let Some(meta) = changed {
        state.bus.send(StreamMsg::WorkerMeta { thread_id, meta });
    }
}

pub async fn refresh_cache_view(state: &AppState, running: &Running, guards: bool) {
    let ctx = crate::services::live::context_tokens(state, running).await;
    let fx = running.apply(WorkerEvent::MetaRefresh { engine: &running.engine, guards, context_tokens: ctx }, crate::db::now_ms());
    let meta = match fx.meta_changed {
        Some(meta) => meta,
        None if fx.need_estimate => crate::services::live::meta_of(state, running).await,
        None => return,
    };
    state.bus.send(StreamMsg::WorkerMeta { thread_id: running.thread_id, meta });
}

pub fn on_turn_end(state: &AppState, running: &Running) {
    let restart = running.apply(WorkerEvent::RestartTaken, crate::db::now_ms()).restart;
    let holds = crate::services::held::engine_holds(state, &running.engine);
    if restart {
        crate::services::delivery::enqueue(state, running.thread_id, crate::services::delivery::Job::Restart);
    }
    if holds {
        crate::services::delivery::enqueue(state, running.thread_id, crate::services::delivery::Job::Flush);
    }
    running.apply(WorkerEvent::TurnClosed, crate::db::now_ms());
}
