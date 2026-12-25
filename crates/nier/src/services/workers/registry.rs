use crate::util::sync::lock;
use super::*;
use crate::AppState;
use crate::engine::{Engine, EngineResult, WorkerHandle};
use crate::services::stream::StreamMsg;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub struct Running {
    pub worker_id: i64,
    pub thread_id: i64,
    pub engine: String,
    pub handle: WorkerHandle,
    /// Held while text is entered: a paste and typed keys that mix would submit two messages as one.
    pub(super) input: tokio::sync::Mutex<()>,
    status: Mutex<Status>,
}

impl Running {
    pub fn read<R>(&self, f: impl FnOnce(&Status) -> R) -> R {
        f(&lock(&self.status))
    }

    #[doc(hidden)]
    pub fn status_for_tests(&self) -> std::sync::MutexGuard<'_, Status> {
        lock(&self.status)
    }

    pub(super) async fn enter(&self, engine: &dyn Engine, text: &str) -> EngineResult<()> {
        let _one_writer = self.input.lock().await;
        engine.send(&self.handle, text).await
    }

    pub fn apply(&self, ev: WorkerEvent, now: i64) -> Effects {
        transition(&mut lock(&self.status), ev, now)
    }

    pub(super) fn new(worker_id: i64, thread_id: i64, engine: &str, handle: WorkerHandle, now: i64, session_saved: bool) -> Arc<Self> {
        Arc::new(Self {
            worker_id,
            thread_id,
            engine: engine.to_string(),
            handle,
            input: tokio::sync::Mutex::new(()),
            status: Mutex::new(Status::new(now, session_saved)),
        })
    }
}

#[derive(Default)]
pub struct Registry {
    pub(super) running: Mutex<HashMap<i64, Arc<Running>>>,
    pub(crate) start_lock: tokio::sync::Mutex<()>,
    pub(super) side: Mutex<HashSet<String>>,
    changed: tokio::sync::Notify,
}

impl Registry {
    pub fn get(&self, thread_id: i64) -> Option<Arc<Running>> {
        lock(&self.running).get(&thread_id).cloned()
    }

    pub fn all(&self) -> Vec<Arc<Running>> {
        lock(&self.running).values().cloned().collect()
    }

    pub fn len(&self) -> usize {
        lock(&self.running).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn hold_side(&self, name: &str) {
        lock(&self.side).insert(name.to_string());
    }

    pub fn release_side(&self, name: &str) {
        lock(&self.side).remove(name);
    }

    pub(super) fn is_side(&self, name: &str) -> bool {
        lock(&self.side).contains(name)
    }

    pub(super) fn insert(&self, r: Arc<Running>) {
        lock(&self.running).insert(r.thread_id, r);
    }

    pub(super) fn is_current(&self, r: &Running) -> bool {
        lock(&self.running).get(&r.thread_id).is_some_and(|x| x.worker_id == r.worker_id)
    }

    pub(super) fn remove(&self, r: &Running) {
        let mut map = lock(&self.running);
        if map.get(&r.thread_id).is_some_and(|x| x.worker_id == r.worker_id) {
            map.remove(&r.thread_id);
        }
        drop(map);
        self.changed.notify_waiters();
    }

    pub(super) fn notify_changed(&self) {
        self.changed.notify_waiters();
    }

    pub(super) async fn wait_not_stopping(&self, thread_id: i64, limit: std::time::Duration) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.get(thread_id).is_some_and(|r| r.read(|s| s.stopping)) {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return false;
            }
        }
    }
}

pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub(super) fn new_token() -> String {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).expect("os randomness");
    hex::encode(bytes)
}

pub(super) fn broadcast_state(state: &AppState, thread_id: i64, s: &str) {
    state.bus.send(StreamMsg::Worker { thread_id, state: s.to_string() });
}

pub fn count(state: &AppState) -> usize {
    state.workers.len()
}

pub async fn has_open_tool_call(state: &AppState, thread_id: i64) -> bool {
    state.workers.get(thread_id).is_some_and(|r| r.read(|s| !s.open_tools.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{APP_LABEL, EngineEventKind, INTERNAL_MARKER};

    fn user(text: &str) -> EngineEventKind {
        EngineEventKind::UserText { text: text.into() }
    }

    fn assistant(stop: Option<&str>) -> EngineEventKind {
        EngineEventKind::AssistantText { text: "x".into(), message_id: None, stop_reason: stop.map(String::from) }
    }

    #[test]
    fn internal_turn_spans_marker_line_to_next_real_user_line() {
        let mut t = InternalTracker::default();
        assert!(!t.observe(&user("hello")));
        assert!(t.observe(&user(&format!("\n{INTERNAL_MARKER} bootstrap"))));
        assert!(t.observe(&assistant(Some("end_turn"))));
        assert!(t.observe(&assistant(None)));
        assert!(t.observe(&EngineEventKind::ToolCall { id: "1".into(), name: "Write".into(), input: serde_json::Value::Null }));
        assert!(!t.observe(&user("real")));
        assert!(!t.observe(&assistant(Some("end_turn"))));
        assert!(t.observe(&user(&format!("{INTERNAL_MARKER} handoff"))));
        assert!(t.observe(&assistant(None)));
        assert!(t.observe(&user(&crate::engine::handoff_prompt(std::path::Path::new("/t/h.md")))));
        assert!(!t.observe(&user(&format!("{APP_LABEL}\nScripts the user ran from Nier:"))));
    }

    fn stopping_worker(reg: &Registry) -> Arc<Running> {
        let r = Running::new(1, 7, "claude-code", WorkerHandle { name: "w".into() }, 0, false);
        r.apply(WorkerEvent::StopBegin, 0);
        reg.insert(r.clone());
        r
    }

    #[tokio::test(start_paused = true)]
    async fn the_wait_for_a_stopping_worker_ends_on_its_removal_without_a_timer_tick() {
        let reg = Arc::new(Registry::default());
        let r = stopping_worker(&reg);
        let start = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let reg = reg.clone();
            async move { reg.wait_not_stopping(7, std::time::Duration::from_secs(300)).await }
        });
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());
        reg.remove(&r);
        assert!(waiter.await.unwrap());
        assert_eq!(start.elapsed(), std::time::Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn the_wait_for_a_stopping_worker_ends_when_the_swap_is_aborted_and_gives_up_at_the_limit() {
        let reg = Arc::new(Registry::default());
        let r = stopping_worker(&reg);
        let start = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let reg = reg.clone();
            async move { reg.wait_not_stopping(7, std::time::Duration::from_secs(300)).await }
        });
        tokio::task::yield_now().await;
        r.apply(WorkerEvent::SwapAborted, 0);
        reg.notify_changed();
        assert!(waiter.await.unwrap());
        assert_eq!(start.elapsed(), std::time::Duration::ZERO);
        r.apply(WorkerEvent::StopBegin, 0);
        assert!(!reg.wait_not_stopping(7, std::time::Duration::from_secs(300)).await);
        assert_eq!(start.elapsed(), std::time::Duration::from_secs(300));
    }

    #[test]
    fn token_hash_is_stable_hex() {
        assert_eq!(token_hash("a"), token_hash("a"));
        assert_ne!(token_hash("a"), token_hash("b"));
        assert_eq!(token_hash("a").len(), 64);
    }
}
