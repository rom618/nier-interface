use crate::AppState;
use crate::engine::{EngineEventKind, WorkerHandle};
use crate::services::stream::StreamMsg;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct InternalTracker {
    active: bool,
}

impl InternalTracker {
    pub fn observe(&mut self, kind: &EngineEventKind) -> bool {
        if let EngineEventKind::UserText { text } = kind {
            self.active = crate::engine::is_internal(text);
            return self.active;
        }
        self.active
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BgShell {
    pub id: String,
    pub command: String,
    pub started: i64,
    pub ended: Option<i64>,
}

pub(super) const MAX_BG_SHELLS: usize = 50;

pub(super) const ACTIVITY_WRITE_MS: i64 = 1000;

pub struct Status {
    pub bg_shells: Vec<BgShell>,
    pub bash_cmds: HashMap<String, String>,
    pub working: bool,
    pub open_tools: HashSet<String>,
    pub tools_idle_since: i64,
    pub fg_bash: HashMap<String, i64>,
    pub bg_confirmed: u64,
    pub awaiting_bootstrap: bool,
    pub last_activity: i64,
    pub(super) last_activity_write: i64,
    pub last_growth: i64,
    pub tracker: InternalTracker,
    pub stopping: bool,
    pub stuck_reported: bool,
    pub session_saved: bool,
    pub session_id: Option<String>,
    pub context_tokens: i64,
    pub ctx_window: Option<i64>,
    pub last_warm: i64,
    pub warm_ok_at: i64,
    pub warm_failed: bool,
    pub warm_paused: bool,
    pub turn: crate::services::activity::TurnState,
    pub skills: Vec<(String, String)>,
    pub compacting_since: Option<i64>,
    pub task_calls: HashSet<String>,
    pub restart_pending: bool,
    pub turn_open: bool,
    pub meta: Option<crate::services::live::WorkerMeta>,
    pub last_model: Option<String>,
    pub last_usage: i64,
    pub estimate_cache: (Option<i64>, Option<i64>),
    pub expect_bg: HashSet<String>,
    pub expect_stop: HashSet<String>,
    pub reply: crate::services::auto_items::TurnReply,
}

pub struct Running {
    pub worker_id: i64,
    pub thread_id: i64,
    pub engine: String,
    pub handle: WorkerHandle,
    pub status: Mutex<Status>,
}

impl Running {
    pub(super) fn new(worker_id: i64, thread_id: i64, engine: &str, handle: WorkerHandle, now: i64, session_saved: bool) -> Arc<Self> {
        Arc::new(Self {
            worker_id,
            thread_id,
            engine: engine.to_string(),
            handle,
            status: Mutex::new(Status {
                bg_shells: Vec::new(),
                bash_cmds: HashMap::new(),
                working: false,
                open_tools: HashSet::new(),
                tools_idle_since: 0,
                fg_bash: HashMap::new(),
                bg_confirmed: 0,
                awaiting_bootstrap: false,
                last_activity: now,
                last_activity_write: 0,
                last_growth: now,
                tracker: InternalTracker::default(),
                stopping: false,
                stuck_reported: false,
                session_saved,
                session_id: None,
                context_tokens: 0,
                ctx_window: None,
                last_warm: 0,
                warm_ok_at: 0,
                warm_failed: false,
                warm_paused: false,
                turn: Default::default(),
                skills: Vec::new(),
                compacting_since: None,
                task_calls: HashSet::new(),
                restart_pending: false,
                turn_open: false,
                meta: None,
                last_model: None,
                last_usage: 0,
                estimate_cache: (None, None),
                expect_bg: HashSet::new(),
                expect_stop: HashSet::new(),
                reply: Default::default(),
            }),
        })
    }
}

#[derive(Default)]
pub struct Registry {
    pub(super) running: Mutex<HashMap<i64, Arc<Running>>>,
    pub(super) start_lock: tokio::sync::Mutex<()>,
    pub(super) side: Mutex<HashSet<String>>,
}

impl Registry {
    pub fn get(&self, thread_id: i64) -> Option<Arc<Running>> {
        self.running.lock().unwrap().get(&thread_id).cloned()
    }

    pub fn all(&self) -> Vec<Arc<Running>> {
        self.running.lock().unwrap().values().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.running.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn hold_side(&self, name: &str) {
        self.side.lock().unwrap().insert(name.to_string());
    }

    pub fn release_side(&self, name: &str) {
        self.side.lock().unwrap().remove(name);
    }

    pub(super) fn is_side(&self, name: &str) -> bool {
        self.side.lock().unwrap().contains(name)
    }

    pub(super) fn insert(&self, r: Arc<Running>) {
        self.running.lock().unwrap().insert(r.thread_id, r);
    }

    pub(super) fn is_current(&self, r: &Running) -> bool {
        self.running.lock().unwrap().get(&r.thread_id).is_some_and(|x| x.worker_id == r.worker_id)
    }

    pub(super) fn remove(&self, r: &Running) {
        let mut map = self.running.lock().unwrap();
        if map.get(&r.thread_id).is_some_and(|x| x.worker_id == r.worker_id) {
            map.remove(&r.thread_id);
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
    state.workers.get(thread_id).is_some_and(|r| !r.status.lock().unwrap().open_tools.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{APP_LABEL, INTERNAL_MARKER};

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

    #[test]
    fn token_hash_is_stable_hex() {
        assert_eq!(token_hash("a"), token_hash("a"));
        assert_ne!(token_hash("a"), token_hash("b"));
        assert_eq!(token_hash("a").len(), 64);
    }
}
