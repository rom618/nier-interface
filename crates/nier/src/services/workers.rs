use crate::AppState;
use crate::db::events as events_q;
use crate::db::workers::{self as q, InsertOutcome};
use crate::db::{now_ms, pending as pending_q, topics as topics_q};
use crate::engine::{EngineError, EngineEvent, EngineEventKind, Key, WorkerHandle, WorkerSpec};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bootstrap::{self, HandoffState, TailItem};
use crate::services::bugs::{self, BugKind};
use crate::services::conversation::{self, Append, EventView, MAX_MESSAGE_BYTES};
use crate::services::stream::StreamMsg;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const INTERRUPT_NOTICE: &str = "[Request interrupted by user";
const MAX_TOOL_RESULT_BYTES: usize = 20_000;
const COMPACT_TIMEOUT_MS: i64 = 10 * 60_000;
const CTRL_B_READY_MS: i64 = 15_000;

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

const MAX_BG_SHELLS: usize = 50;
const ACTIVITY_WRITE_MS: i64 = 1000;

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
    last_activity_write: i64,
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
    fn new(worker_id: i64, thread_id: i64, engine: &str, handle: WorkerHandle, now: i64, session_saved: bool) -> Arc<Self> {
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
    running: Mutex<HashMap<i64, Arc<Running>>>,
    start_lock: tokio::sync::Mutex<()>,
    side: Mutex<HashSet<String>>,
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

    fn is_side(&self, name: &str) -> bool {
        self.side.lock().unwrap().contains(name)
    }

    fn insert(&self, r: Arc<Running>) {
        self.running.lock().unwrap().insert(r.thread_id, r);
    }

    fn is_current(&self, r: &Running) -> bool {
        self.running.lock().unwrap().get(&r.thread_id).is_some_and(|x| x.worker_id == r.worker_id)
    }

    fn remove(&self, r: &Running) {
        let mut map = self.running.lock().unwrap();
        if map.get(&r.thread_id).is_some_and(|x| x.worker_id == r.worker_id) {
            map.remove(&r.thread_id);
        }
    }
}

pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn new_token() -> String {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).expect("os randomness");
    hex::encode(bytes)
}

fn broadcast_state(state: &AppState, thread_id: i64, s: &str) {
    state.bus.send(StreamMsg::Worker { thread_id, state: s.to_string() });
}

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[cut]", &text[..end])
}

pub fn count(state: &AppState) -> usize {
    state.workers.len()
}

pub async fn has_open_tool_call(state: &AppState, thread_id: i64) -> bool {
    state.workers.get(thread_id).is_some_and(|r| !r.status.lock().unwrap().open_tools.is_empty())
}

const TAIL_LEN: i64 = 20;

async fn tail_for(state: &AppState, thread_id: i64, after_seq: Option<i64>) -> ServiceResult<(Vec<TailItem>, i64)> {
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

async fn set_dead(state: &AppState, worker_id: i64) -> ServiceResult<()> {
    q::set_state(&state.pool, worker_id, "dead").await?;
    crate::services::pending::expire_for_worker(state, worker_id).await?;
    crate::services::agent_keys::revoke_for_worker(&state.pool, worker_id).await
}

async fn mark_dead(state: &AppState, r: &Running) {
    if let Err(e) = set_dead(state, r.worker_id).await {
        tracing::error!(error = %e, "worker state write failed");
    }
    state.workers.remove(r);
    broadcast_state(state, r.thread_id, "dead");
}

pub async fn ensure(state: &AppState, thread_id: i64) -> ServiceResult<Arc<Running>> {
    state.disk.ensure_room()?;
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    match thread.state.as_str() {
        "done" => return Err(ServiceError::Conflict("thread is done".into())),
        "paused" => return Err(ServiceError::Conflict("thread is paused".into())),
        _ => {}
    }
    let waited = std::time::Instant::now();
    while state.workers.get(thread_id).is_some_and(|r| r.status.lock().unwrap().stopping) {
        if waited.elapsed() > Duration::from_secs(300) {
            return Err(ServiceError::Conflict("worker swap did not finish".into()));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _guard = state.workers.start_lock.lock().await;
    if let Some(running) = state.workers.get(thread_id) {
        if state.engine.alive(&running.handle).await {
            return Ok(running);
        }
        let was_warm = q::get(&state.pool, running.worker_id).await?.is_some_and(|w| w.state == "warm");
        let context = if was_warm { Some(died_context(state, running.worker_id, "its tmux session was found gone when a message was sent").await) } else { None };
        mark_dead(state, &running).await;
        if let Some(context) = context {
            bugs::report_with(state, BugKind::WorkerDied, None, &format!("worker {} of thread {thread_id} is gone", running.worker_id), context).await;
        }
    }
    if let Some(row) = q::live_for_thread(&state.pool, thread_id).await? {
        let handle = WorkerHandle { name: row.tmux_name.clone() };
        if state.engine.alive(&handle).await {
            bugs::report(state, BugKind::TwoWorkersOneThread, None, &format!("worker row {} alive but not tracked", row.id)).await;
            return Err(ServiceError::Conflict("a worker for this thread is not tracked".into()));
        }
        set_dead(state, row.id).await?;
    }
    let previous = previous_session(state, &thread).await?;
    let started = start_worker(state, &thread, previous.clone()).await?;
    if let Some(session) = previous
        && started.status.lock().unwrap().session_id.as_deref() == Some(session.as_str())
    {
        mark_resume(state, thread_id, &session).await;
    }
    Ok(started)
}

pub const RESUME_TEXT: &str = "Resumed the full session";

async fn previous_session(state: &AppState, thread: &topics_q::ThreadRow) -> ServiceResult<Option<String>> {
    if !state.engine.has(&thread.engine, "resume") {
        return Ok(None);
    }
    let Some(row) = q::last_with_session(&state.pool, thread.id).await? else { return Ok(None) };
    let Some(session) = row.session_id.clone() else { return Ok(None) };
    let reset_after = events_q::last_reset(&state.pool, thread.id).await?.is_some_and(|(_, ts, _)| ts >= row.started);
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

async fn mark_resume(state: &AppState, thread_id: i64, session: &str) {
    let body = json!({"kind": "resume", "text": RESUME_TEXT, "session_id": session});
    if let Err(e) = conversation::append(state, Append { thread_id, kind: "marker", role: "system", body, internal: false, source_uuid: None, ts: None }).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("resume marker write failed: {e}")).await;
    }
}

async fn bootstrap_text(state: &AppState, thread: &topics_q::ThreadRow, topic: &topics_q::TopicRow, folder: &std::path::Path) -> ServiceResult<String> {
    let had_previous = q::count_for_thread(&state.pool, thread.id).await? > 0;
    let reset = events_q::last_reset(&state.pool, thread.id).await?;
    let tail_after = reset.as_ref().filter(|(_, _, kind)| kind == "clear").map(|(seq, _, _)| *seq);
    let (tail, live_rows) = tail_for(state, thread.id, tail_after).await?;
    let terminal_end = events_q::latest_terminal_end(&state.pool, thread.id).await?;
    let rewound = reset.as_ref().is_some_and(|(_, _, kind)| kind == "rewind");
    let cut = if rewound { events_q::last_rewind_cut(&state.pool, thread.id).await? } else { None };
    let cleared = reset.as_ref().filter(|(_, _, kind)| kind == "clear");
    let handoff = bootstrap::latest_handoff(folder, thread.id, cut).filter(|h| cleared.is_none_or(|(_, ts, _)| h.modified_ms >= *ts) && terminal_end.is_none_or(|t| h.modified_ms >= t));
    if let Some(h) = &handoff {
        let last_ts = events_q::last_visible_ts(&state.pool, thread.id).await?;
        if bootstrap::is_stale(h.modified_ms, last_ts) {
            let newer = events_q::count_visible_since(&state.pool, thread.id, h.modified_ms).await?;
            if newer > live_rows {
                bugs::report(state, BugKind::HandoffStale, None, &format!("handoff {} is older than the last visible event and the bootstrap tail lost {} newer events", h.path.display(), newer - live_rows)).await;
            }
        }
    } else if had_previous && !tail.is_empty() && !rewound {
        bugs::report(state, BugKind::BootstrapNoHandoff, None, &format!("thread {} restarted without a handoff file", thread.id)).await;
    }
    let handoff_state = match handoff {
        Some(h) => HandoffState::Present { text: h.text },
        None => HandoffState::Missing,
    };
    let block = crate::services::topics::topic_block(state, topic, &thread.engine).await?;
    Ok(bootstrap::build(&block, &handoff_state, &tail, state.engine.has(&thread.engine, "tool_search")))
}

async fn start_worker(state: &AppState, thread: &topics_q::ThreadRow, resume: Option<String>) -> ServiceResult<Arc<Running>> {
    if let Some(session) = &resume {
        match start_worker_inner(state, thread, Some(session.clone())).await {
            Ok(r) => return Ok(r),
            Err(e) => tracing::warn!(error = %e, thread = thread.id, "resume failed, starting cold"),
        }
    }
    start_worker_inner(state, thread, None).await
}

const RESTART_BEFORE_READ: &str = "the agent restarted before reading this message; retry it";

async fn release_unechoed(state: &AppState, thread_id: i64, resumed: bool) -> ServiceResult<()> {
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

async fn start_worker_inner(state: &AppState, thread: &topics_q::ThreadRow, resume: Option<String>) -> ServiceResult<Arc<Running>> {
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let folder = std::path::PathBuf::from(&topic.folder);
    crate::services::slots::ensure_slot(state, topic.id).await?;
    release_unechoed(state, thread.id, resume.is_some()).await?;
    let text = match &resume {
        Some(_) => None,
        None => Some(bootstrap_text(state, thread, &topic, &folder).await?),
    };
    let token = new_token();
    let now = now_ms();
    let worker_id = match q::insert(&state.pool, thread.id, &thread.engine, &token_hash(&token), now).await? {
        InsertOutcome::Inserted(id) => id,
        InsertOutcome::LiveWorkerExists => {
            bugs::report(state, BugKind::TwoWorkersOneThread, None, &format!("second worker requested for thread {}", thread.id)).await;
            return Err(ServiceError::Conflict("thread already has a worker".into()));
        }
    };
    let areas = crate::services::topic_files::Areas::of(&state.config, topic.id, &topic.folder);
    if let Err(e) = crate::services::topic_files::ensure_layout(&areas) {
        tracing::warn!(error = %e, topic = topic.id, "topic layout not created before worker start");
    }
    let scratch = areas.scratch;
    let name = crate::engine::multi::worker_name(&thread.engine, worker_id);
    let spec_had_bootstrap = text.is_some();
    let agent_key = crate::services::agent_keys::create_for_worker(&state.pool, worker_id).await?;
    let (perm_mode, notice) = crate::services::topic_ops::worker_mode(state, &topic, &thread.engine);
    match notice {
        crate::services::topic_ops::Notice::None => {}
        crate::services::topic_ops::Notice::AutoOff => notice_once(state, thread.id, crate::services::topic_ops::AUTO_OFF_NOTICE).await?,
        crate::services::topic_ops::Notice::Unchecked => notice_once(state, thread.id, &crate::services::topic_ops::unchecked_text(state, &thread.engine)).await?,
    }
    let spec = WorkerSpec {
        name: name.clone(),
        cwd: folder,
        model: crate::services::topic_ops::effective_model(state, thread).unwrap_or_default(),
        effort: crate::services::topic_ops::effective_effort(state, thread),
        perm_mode: perm_mode.to_string(),
        env: vec![("NIER_WORKER_TOKEN".into(), token), ("NIER_AGENT_KEY".into(), agent_key)],
        settings_dir: state.config.workers_dir.join(worker_id.to_string()),
        bootstrap: text,
        extra_dirs: vec![scratch],
        allow_rules: crate::services::perm_rules::allow_list(state, topic.id).await?,
        resume: resume.map(|session| crate::engine::Resume { session, fork: false }),
        ephemeral: false,
    };
    let handle = match state.engine.start(spec).await {
        Ok(h) => h,
        Err(e) => {
            set_dead(state, worker_id).await?;
            if matches!(e, EngineError::StartBlocked) {
                bugs::report(state, BugKind::WorkerStartBlocked, None, &format!("worker {worker_id} of thread {} wrote no transcript (trust dialog?)", thread.id)).await;
            }
            return Err(ServiceError::Internal(format!("worker did not start: {e}")));
        }
    };
    let rx = state.engine.events(&handle).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
    let running = Running::new(worker_id, thread.id, &thread.engine, handle.clone(), now, false);
    running.status.lock().unwrap().awaiting_bootstrap = spec_had_bootstrap;
    state.workers.insert(running.clone());
    q::set_state(&state.pool, worker_id, "warm").await?;
    save_session(state, &running).await;
    spawn_pump(state.clone(), running.clone(), rx);
    broadcast_state(state, thread.id, "warm");
    Ok(running)
}

async fn notice_once(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<()> {
    if !events_q::has_notice(&state.pool, thread_id, text).await? {
        conversation::append(state, Append { thread_id, kind: "notice", role: "system", body: json!({"text": text}), internal: false, source_uuid: None, ts: None }).await?;
    }
    Ok(())
}

async fn save_session(state: &AppState, running: &Running) {
    if running.status.lock().unwrap().session_saved {
        return;
    }
    if let Some(session) = state.engine.session_id(&running.handle).await {
        if q::set_session(&state.pool, running.worker_id, &session).await.is_ok() {
            crate::services::transcripts::record_nier_session(state, running.worker_id, &session).await;
            let mut s = running.status.lock().unwrap();
            s.session_saved = true;
            s.session_id = Some(session);
        }
    }
}

fn spawn_pump(state: AppState, running: Arc<Running>, mut rx: tokio::sync::mpsc::Receiver<EngineEvent>) {
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            handle_event(&state, &running, event).await;
        }
    });
}

struct Observed {
    internal: bool,
    working_changed: Option<bool>,
    tasks_changed: bool,
    shells_changed: bool,
    drift: Option<(&'static str, String)>,
}

fn observe(running: &Running, kind: &EngineEventKind, now: i64) -> Observed {
    let mut s = running.status.lock().unwrap();
    let internal = s.tracker.observe(kind);
    let before = s.working;
    let mut tasks_changed = false;
    let mut shells_changed = false;
    let mut drift = None;
    s.last_activity = now;
    s.last_growth = now;
    match kind {
        EngineEventKind::UserText { text } if text.starts_with(INTERRUPT_NOTICE) => {
            s.awaiting_bootstrap = false;
            s.working = false;
            s.open_tools.clear();
            s.fg_bash.clear();
        }
        EngineEventKind::UserText { .. } => {
            if !before {
                s.turn.start(now);
                s.reply.start(now);
            }
            s.reply.user_text();
            s.working = true;
            s.turn_open = true;
            s.stuck_reported = false;
        }
        EngineEventKind::AssistantText { text, stop_reason, .. } if stop_reason.as_deref() != Some("tool_use") => {
            if !internal {
                s.reply.said(text);
            }
            s.working = false;
            s.turn_open = true;
        }
        EngineEventKind::ToolCall { id, name, input } => {
            s.reply.tool(name, input);
            s.open_tools.insert(id.clone());
            if crate::services::tasks::is_task_tool(name) {
                s.task_calls.insert(id.clone());
            }
            if name == "Bash" {
                if input.get("run_in_background").and_then(Value::as_bool) != Some(true) {
                    s.fg_bash.insert(id.clone(), now);
                }
                s.bash_cmds.insert(id.clone(), input.get("command").and_then(Value::as_str).unwrap_or("").to_string());
            }
            if name == "Monitor" {
                s.bash_cmds.insert(id.clone(), format!("monitor: {}", input.get("description").and_then(Value::as_str).unwrap_or("")));
            }
            if name == "Monitor" || (name == "Bash" && input.get("run_in_background").and_then(Value::as_bool) == Some(true)) {
                s.expect_bg.insert(id.clone());
            }
            if matches!(name.as_str(), "TaskStop" | "KillShell") {
                s.expect_stop.insert(id.clone());
            }
            s.turn.tool_call(id, name, input);
            s.working = true;
            s.turn_open = true;
        }
        EngineEventKind::ToolResult { tool_use_id, content, is_error } => {
            let (wants_bg, wants_stop) = (s.expect_bg.remove(tool_use_id), s.expect_stop.remove(tool_use_id));
            if !is_error && wants_bg && crate::services::activity::background_id(content).is_none() {
                drift = Some(("background-start", format!("a background command or monitor result has no background id: {}", clip(content, 300))));
            }
            if !is_error && wants_stop && crate::services::activity::stopped_id(content).is_none() {
                drift = Some(("background-stop", format!("a stop result names no stopped shell or task: {}", clip(content, 300))));
            }
            if s.open_tools.remove(tool_use_id) && s.open_tools.is_empty() {
                s.tools_idle_since = now;
            }
            s.fg_bash.remove(tool_use_id);
            tasks_changed = s.task_calls.remove(tool_use_id);
            let command = s.bash_cmds.remove(tool_use_id);
            if content.starts_with(crate::services::activity::BG_RESULT_PREFIX) {
                s.bg_confirmed += 1;
            }
            if let Some(id) = crate::services::activity::background_id(content)
                && !s.bg_shells.iter().any(|b| b.id == id)
            {
                s.bg_shells.push(BgShell { id, command: command.unwrap_or_default(), started: now, ended: None });
                if s.bg_shells.len() > MAX_BG_SHELLS {
                    s.bg_shells.remove(0);
                }
                shells_changed = true;
            }
            if let Some(stopped) = crate::services::activity::stopped_id(content)
                && let Some(shell) = s.bg_shells.iter_mut().find(|b| b.id == stopped && b.ended.is_none())
            {
                shell.ended = Some(now);
                shells_changed = true;
            }
            s.turn.tool_result(tool_use_id, content);
            s.turn_open = true;
        }
        EngineEventKind::HarnessText { text } => {
            if crate::services::activity::notification_drift(text) {
                drift = Some(("task-notification", format!("a task notification has no task id or status: {}", clip(text, 300))));
            }
            if let Some(done) = crate::services::activity::notification_done(text)
                && let Some(shell) = s.bg_shells.iter_mut().find(|b| b.id == done && b.ended.is_none())
            {
                shell.ended = Some(now);
                shells_changed = true;
            }
        }
        EngineEventKind::Skills { list } => s.skills = list.clone(),
        EngineEventKind::Compacted => s.compacting_since = None,
        EngineEventKind::TurnEnd => {
            s.awaiting_bootstrap = false;
            s.working = false;
        }
        EngineEventKind::Usage { model, input, cache_write, cache_read, output, .. } => {
            s.last_model = Some(model.clone());
            s.context_tokens = input + cache_write + cache_read;
            s.turn.tokens += output;
        }
        EngineEventKind::ContextWindow { tokens } => s.ctx_window = Some(*tokens),
        _ => {}
    }
    Observed { internal, working_changed: (s.working != before).then_some(s.working), tasks_changed, shells_changed, drift }
}

async fn handle_event(state: &AppState, running: &Running, event: EngineEvent) {
    let now = now_ms();
    let observed = observe(running, &event.kind, now);
    let estimate = match event.kind {
        EngineEventKind::Usage { .. } => {
            let mut s = running.status.lock().unwrap();
            s.last_usage = s.last_usage.max(event.ts.unwrap_or(now));
            s.meta.is_none()
        }
        EngineEventKind::ContextWindow { .. } => running.status.lock().unwrap().meta.is_none(),
        _ => false,
    };
    let thread_id = running.thread_id;
    let uuid = event.uuid.clone();
    let appended = match &event.kind {
        EngineEventKind::Unknown { kind } => {
            bugs::report(state, BugKind::TranscriptUnknownType, Some(kind), &format!("transcript line type {kind} is not known")).await;
            None
        }
        EngineEventKind::Unreadable { message } => {
            bugs::report(state, BugKind::TranscriptUnreadable, None, message).await;
            None
        }
        EngineEventKind::Skills { .. } | EngineEventKind::TurnEnd | EngineEventKind::ContextWindow { .. } => None,
        EngineEventKind::Notice { text } => Some(Append { thread_id, kind: "notice", role: "system", body: json!({"text": text}), internal: false, source_uuid: uuid, ts: event.ts }),
        EngineEventKind::Compacted => Some(Append { thread_id, kind: "marker", role: "system", body: json!({"kind": "compact", "text": "Conversation compacted"}), internal: false, source_uuid: uuid, ts: event.ts }),
        EngineEventKind::HarnessText { text } => Some(Append { thread_id, kind: "harness", role: "system", body: json!({"text": text}), internal: true, source_uuid: uuid, ts: event.ts }),
        EngineEventKind::UserText { text } if text.starts_with(INTERRUPT_NOTICE) => {
            Some(Append { thread_id, kind: "notice", role: "system", body: json!({"text": text}), internal: observed.internal, source_uuid: uuid, ts: event.ts })
        }
        EngineEventKind::UserText { text } => {
            let claimed = match (&uuid, observed.internal) {
                (Some(u), false) => conversation::claim_echo(state, thread_id, text, u).await,
                _ => Ok(None),
            };
            match claimed {
                Ok(Some(_)) => None,
                Ok(None) => Some(Append { thread_id, kind: "user_text", role: "user", body: json!({"text": text}), internal: observed.internal, source_uuid: uuid, ts: event.ts }),
                Err(e) => {
                    bugs::report(state, BugKind::DbWriteFailed, None, &format!("echo of a message of thread {thread_id} not matched, not shown twice: {e}")).await;
                    None
                }
            }
        }
        EngineEventKind::AssistantText { text, message_id, .. } => {
            Some(Append { thread_id, kind: "assistant_text", role: "assistant", body: json!({"text": text, "message_id": message_id}), internal: observed.internal, source_uuid: uuid, ts: event.ts })
        }
        EngineEventKind::ToolCall { id, name, input } => Some(Append { thread_id, kind: "tool_call", role: "assistant", body: json!({"id": id, "name": name, "input": input}), internal: observed.internal, source_uuid: uuid, ts: event.ts }),
        EngineEventKind::ToolResult { tool_use_id, content, is_error } => Some(Append {
            thread_id,
            kind: "tool_result",
            role: "tool",
            body: json!({"tool_use_id": tool_use_id, "content": clip(content, MAX_TOOL_RESULT_BYTES), "is_error": is_error}),
            internal: observed.internal,
            source_uuid: uuid,
            ts: event.ts,
        }),
        EngineEventKind::ShellOutput { stdout, stderr, cwd } => Some(Append {
            thread_id,
            kind: "shell_output",
            role: "tool",
            body: json!({"stdout": clip(stdout, MAX_TOOL_RESULT_BYTES), "stderr": clip(stderr, MAX_TOOL_RESULT_BYTES), "cwd": cwd}),
            internal: observed.internal,
            source_uuid: uuid,
            ts: event.ts,
        }),
        EngineEventKind::Usage { model, input, cache_write, cache_read, output, message_id } => Some(Append {
            thread_id,
            kind: "usage",
            role: "assistant",
            body: json!({"model": model, "input": input, "cache_write": cache_write, "cache_read": cache_read, "output": output, "message_id": message_id, "session_id": running.status.lock().unwrap().session_id}),
            internal: true,
            source_uuid: uuid,
            ts: event.ts,
        }),
    };
    if let Some(a) = appended {
        match conversation::append(state, a).await {
            Ok(Some(view)) if view.kind == "assistant_text" && !observed.internal => running.status.lock().unwrap().reply.event_id = Some(view.id),
            Ok(_) => {}
            Err(e) => bugs::report(state, BugKind::DbWriteFailed, None, &format!("event write failed: {e}")).await,
        }
    }
    let write_activity = {
        let mut s = running.status.lock().unwrap();
        let due = now - s.last_activity_write >= ACTIVITY_WRITE_MS;
        if due {
            s.last_activity_write = now;
        }
        due
    };
    if write_activity && let Err(e) = q::touch(&state.pool, running.worker_id, now).await {
        tracing::error!(error = %e, "worker activity write failed");
    }
    if let Some(working) = observed.working_changed
        && state.workers.is_current(running)
    {
        broadcast_state(state, thread_id, if working { "working" } else { "warm" });
    }
    if let Some((what, message)) = &observed.drift {
        bugs::report(state, BugKind::EngineWordingDrift, Some(*what), message).await;
    }
    if observed.tasks_changed {
        crate::services::tasks::publish(state, thread_id).await;
    }
    if observed.shells_changed {
        crate::services::subagents::publish(state, thread_id).await;
    }
    if !observed.internal {
        crate::services::activity::publish(state, running).await;
    }
    if estimate {
        let meta = crate::services::live::meta_of(state, running).await;
        state.bus.send(StreamMsg::WorkerMeta { thread_id, meta });
    }
    save_session(state, running).await;
    let ended = match &event.kind {
        EngineEventKind::TurnEnd => true,
        EngineEventKind::UserText { text } => text.starts_with(INTERRUPT_NOTICE),
        _ => false,
    };
    if ended {
        if matches!(event.kind, EngineEventKind::TurnEnd) && !observed.internal {
            let reply = std::mem::take(&mut running.status.lock().unwrap().reply);
            crate::services::auto_items::after_turn(state, thread_id, reply);
        }
        on_turn_end(state, running);
    }
}

fn mark_working(running: &Running) -> bool {
    let mut s = running.status.lock().unwrap();
    let now = now_ms();
    let was = s.working;
    if !s.working {
        s.turn.start(now);
        s.reply.start(now);
    }
    s.working = true;
    s.turn_open = true;
    s.last_activity = now;
    s.last_growth = now;
    s.stuck_reported = false;
    was
}

pub async fn send_raw(state: &AppState, thread_id: i64, text: &str, event: Append) -> ServiceResult<EventView> {
    let running = ensure(state, thread_id).await?;
    let event = conversation::append(state, event).await?.ok_or_else(|| ServiceError::Internal("event was not stored".into()))?;
    wait_bootstrap_turn(state, &running).await;
    mark_working(&running);
    broadcast_state(state, thread_id, "working");
    state.engine.send(&running.handle, text).await.map_err(|e| ServiceError::Internal(format!("message not sent: {e}")))?;
    Ok(event)
}

async fn wait_bootstrap_turn(state: &AppState, running: &Running) {
    let deadline = std::time::Instant::now() + Duration::from_millis(state.config.bootstrap_wait_ms);
    while running.status.lock().unwrap().awaiting_bootstrap {
        if std::time::Instant::now() >= deadline {
            running.status.lock().unwrap().awaiting_bootstrap = false;
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub async fn deliver_text(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<()> {
    state.disk.ensure_room()?;
    let running = ensure(state, thread_id).await?;
    wait_bootstrap_turn(state, &running).await;
    let was_working = mark_working(&running);
    broadcast_state(state, thread_id, "working");
    if let Err(e) = state.engine.send(&running.handle, text).await {
        if !was_working {
            running.status.lock().unwrap().working = false;
            broadcast_state(state, thread_id, "warm");
        }
        return Err(ServiceError::Internal(format!("message not sent: {e}")));
    }
    Ok(())
}

pub struct Accepted {
    pub event: EventView,
    pub sent_text: String,
    pub outbox: Option<Vec<crate::db::items::ItemRow>>,
}

/// One message for the agent: the person's own words first, as a plain line the company judge reads as theirs, then Nier's notes under the app label. Typed, never pasted, so it stays plain in the transcript.
pub fn message_parts(own: &str, answers: Option<&str>, notes: &[&str]) -> String {
    let person = match answers {
        Some(a) => format!("{own}\n\n{a}"),
        None => own.to_string(),
    };
    if notes.is_empty() {
        person
    } else {
        format!("{person}\n\n{}", crate::engine::from_app(&notes.join("\n\n")))
    }
}

fn validate_message(text: &str) -> ServiceResult<()> {
    if text.trim().is_empty() {
        return Err(ServiceError::BadRequest("text is empty".into()));
    }
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(ServiceError::BadRequest("text is longer than 100000 bytes".into()));
    }
    crate::services::commands::check_message(text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Person,
    App,
}

pub async fn accept_message(state: &AppState, thread_id: i64, text: &str, origin: Origin, context: Option<&str>, from_held: bool) -> ServiceResult<Accepted> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    match thread.state.as_str() {
        "done" => return Err(ServiceError::Conflict("thread is done".into())),
        "paused" => return Err(ServiceError::Conflict("thread is paused".into())),
        _ => {}
    }
    let outbox = match origin {
        Origin::Person => crate::services::items::take_outbox_block(state, thread.topic_id).await?,
        Origin::App => None,
    };
    let release = |rows: &Option<(String, Vec<crate::db::items::ItemRow>)>| {
        if let Some((_, rows)) = rows {
            state.lanes.release(rows);
        }
    };
    let own = match origin {
        Origin::Person => text.to_string(),
        Origin::App => crate::engine::from_app(text),
    };
    let (answers, ran) = match &outbox {
        Some((_, rows)) => crate::services::items::results_parts(rows),
        None => (None, None),
    };
    let notes: Vec<&str> = [context, ran.as_deref()].into_iter().flatten().collect();
    let sent = message_parts(&own, answers.as_deref(), &notes);
    let sent_text = (sent != text).then_some(sent);
    if let Some((block, rows)) = &outbox
        && let Err(e) = conversation::append(state, crate::services::items::results_event(thread_id, block, rows, None)).await
    {
        release(&outbox);
        return Err(e);
    }
    let appended = if from_held {
        crate::services::delivery::append_flush(state, thread_id, text, sent_text.as_deref(), outbox.is_some()).await
    } else {
        crate::services::delivery::append_message(state, thread_id, text, sent_text.as_deref(), outbox.is_some()).await
    };
    let event = match appended {
        Ok(e) => e,
        Err(e) => {
            release(&outbox);
            return Err(e);
        }
    };
    Ok(Accepted { event, sent_text: sent_text.unwrap_or_else(|| text.to_string()), outbox: outbox.map(|(_, rows)| rows) })
}

pub async fn send_message(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<EventView> {
    send_as(state, thread_id, text, Origin::Person, None).await
}

pub async fn send_with_context(state: &AppState, thread_id: i64, text: &str, context: &str) -> ServiceResult<EventView> {
    send_as(state, thread_id, text, Origin::Person, Some(context)).await
}

pub async fn send_from_app(state: &AppState, thread_id: i64, text: &str) -> ServiceResult<EventView> {
    send_as(state, thread_id, text, Origin::App, None).await
}

async fn send_as(state: &AppState, thread_id: i64, text: &str, origin: Origin, context: Option<&str>) -> ServiceResult<EventView> {
    state.disk.ensure_room()?;
    validate_message(text)?;
    let accepted = accept_message(state, thread_id, text, origin, context, false).await?;
    crate::services::delivery::enqueue(state, thread_id, crate::services::delivery::Job::Message { event_id: accepted.event.id, text: accepted.sent_text, outbox: accepted.outbox });
    Ok(accepted.event)
}

pub enum Posted {
    Sent(EventView),
    Held(i64),
}

pub async fn post_message(state: &AppState, thread_id: i64, text: &str, now: bool) -> ServiceResult<Posted> {
    state.disk.ensure_room()?;
    validate_message(text)?;
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if !now && !text.starts_with('!') && crate::services::held::should_hold(state, &thread).await? {
        return Ok(Posted::Held(crate::services::held::hold(state, thread_id, text).await?));
    }
    Ok(Posted::Sent(send_message(state, thread_id, text).await?))
}

pub fn can(state: &AppState, running: &Running, capability: &str) -> bool {
    state.engine.has(&running.engine, capability)
}

pub fn turn_active(running: &Running) -> bool {
    let s = running.status.lock().unwrap();
    s.working || s.turn_open
}

pub async fn interrupt(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    let running = state.workers.get(thread_id).ok_or_else(|| ServiceError::Conflict("no worker is running".into()))?;
    state.engine.interrupt(&running.handle).await.map_err(|e| ServiceError::Internal(e.to_string()))
}

pub async fn background(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let running = state.workers.get(thread_id).ok_or_else(|| ServiceError::Conflict("no worker is running".into()))?;
    if !can(state, &running, "background") {
        return Err(ServiceError::Conflict(format!("{} has no background commands", running.engine)));
    }
    let (before, oldest) = {
        let s = running.status.lock().unwrap();
        (s.bg_confirmed, s.fg_bash.values().min().copied())
    };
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
    let (ids, oldest) = {
        let s = running.status.lock().unwrap();
        (s.fg_bash.keys().cloned().collect::<Vec<_>>(), s.fg_bash.values().min().copied())
    };
    let Some(oldest) = oldest else { return };
    let state = state.clone();
    tokio::spawn(async move {
        let wait = (oldest + CTRL_B_READY_MS - now_ms()).max(0) as u64;
        tokio::time::sleep(Duration::from_millis(wait)).await;
        for _ in 0..3 {
            let still = state.workers.get(thread_id).is_some_and(|r| {
                let s = r.status.lock().unwrap();
                ids.iter().any(|id| s.fg_bash.contains_key(id))
            });
            if !still || background(&state, thread_id).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

async fn wait_backgrounded(state: &AppState, running: &Running, before: u64) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_millis(state.config.background_wait_ms);
    loop {
        if running.status.lock().unwrap().bg_confirmed > before {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn stop_without_handoff(state: &AppState, running: &Running) {
    running.status.lock().unwrap().stopping = true;
    let _ = state.engine.stop(&running.handle).await;
    mark_dead(state, running).await;
    broadcast_state(state, running.thread_id, "cold");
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

fn is_busy(running: &Running) -> bool {
    let s = running.status.lock().unwrap();
    s.working || !s.open_tools.is_empty() || s.stopping || s.bg_shells.iter().any(|b| b.ended.is_none())
}

async fn background_agents_run(state: &AppState, running: &Running) -> bool {
    let session = running.status.lock().unwrap().session_id.clone();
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
    {
        let mut s = running.status.lock().unwrap();
        if s.compacting_since.is_some() {
            return Err(ServiceError::Conflict("the conversation is already being compacted".into()));
        }
        s.compacting_since = Some(now_ms());
    }
    let text = match focus.map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => format!("/compact {f}"),
        None => "/compact".to_string(),
    };
    if let Err(e) = state.engine.send(&running.handle, &text).await {
        running.status.lock().unwrap().compacting_since = None;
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

async fn chat_thread_is_quiet(state: &AppState, thread_id: i64, now: i64) -> ServiceResult<bool> {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    NoWorker,
    Now,
    AfterTurn,
    NextStart,
}

pub async fn restart_resume(state: &AppState, thread_id: i64) -> ServiceResult<Restart> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let Some(running) = state.workers.get(thread_id) else { return Ok(Restart::NoWorker) };
    let waiting = pending_q::count_open_for_thread(&state.pool, thread_id).await? > 0;
    if busy(state, &running).await || waiting {
        running.status.lock().unwrap().restart_pending = true;
        return Ok(Restart::AfterTurn);
    }
    running.status.lock().unwrap().restart_pending = false;
    let session = running.status.lock().unwrap().session_id.clone();
    match session {
        Some(session) if running.engine == thread.engine && can(state, &running, "resume") => {
            let _guard = state.workers.start_lock.lock().await;
            if state.workers.get(thread_id).is_none_or(|r| r.worker_id != running.worker_id) {
                return Ok(Restart::Now);
            }
            stop_without_handoff(state, &running).await;
            if !matches!(thread.state.as_str(), "done" | "paused") {
                start_worker(state, &thread, Some(session)).await?;
            }
        }
        _ => match swap(state, &running).await {
            Ok(()) => {}
            Err(SwapError::Busy(_)) => {
                running.status.lock().unwrap().restart_pending = true;
                return Ok(Restart::AfterTurn);
            }
            Err(SwapError::NoSummary) => return Ok(Restart::NextStart),
            Err(SwapError::Failed(e)) => return Err(e),
        },
    }
    Ok(Restart::Now)
}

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

#[derive(Debug)]
pub enum SwapError {
    Busy(&'static str),
    NoSummary,
    Failed(ServiceError),
}

impl std::fmt::Display for SwapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SwapError::Busy(why) => f.write_str(why),
            SwapError::NoSummary => f.write_str("the agent did not write its summary"),
            SwapError::Failed(e) => e.fmt(f),
        }
    }
}

impl From<crate::db::DbError> for SwapError {
    fn from(e: crate::db::DbError) -> Self {
        SwapError::Failed(e.into())
    }
}

impl From<SwapError> for ServiceError {
    fn from(e: SwapError) -> Self {
        match e {
            SwapError::Failed(e) => e,
            refused => ServiceError::Conflict(refused.to_string()),
        }
    }
}

pub async fn swap(state: &AppState, running: &Arc<Running>) -> Result<(), SwapError> {
    swap_to(state, running, None).await
}

async fn swap_folder(state: &AppState, running: &Running) -> Result<Option<std::path::PathBuf>, SwapError> {
    if pending_q::count_open_for_thread(&state.pool, running.thread_id).await? > 0 {
        return Err(SwapError::Busy("the agent waits for an answer; answer it first"));
    }
    let Some(thread) = topics_q::get_thread(&state.pool, running.thread_id).await? else { return Ok(None) };
    Ok(topics_q::get_topic(&state.pool, thread.topic_id).await?.map(|t| std::path::PathBuf::from(t.folder)))
}

pub async fn swap_to(state: &AppState, running: &Arc<Running>, engine: Option<&str>) -> Result<(), SwapError> {
    if background_agents_run(state, running).await {
        return Err(SwapError::Busy("background agents are still running; try again when they finish"));
    }
    {
        let mut s = running.status.lock().unwrap();
        let refused = if s.stopping {
            Some("the worker is already stopping")
        } else if s.working || !s.open_tools.is_empty() {
            Some("the agent is working; try again when it is idle")
        } else if s.bg_shells.iter().any(|b| b.ended.is_none()) {
            Some("a background command is still running; try again when it ends")
        } else {
            None
        };
        if let Some(why) = refused {
            return Err(SwapError::Busy(why));
        }
        s.stopping = true;
    }
    let folder = match swap_folder(state, running).await {
        Ok(folder) => folder,
        Err(e) => {
            running.status.lock().unwrap().stopping = false;
            return Err(e);
        }
    };
    let _ = q::set_state(&state.pool, running.worker_id, "stopping").await;
    broadcast_state(state, running.thread_id, "stopping");
    let written = match folder {
        Some(folder) => {
            let path = bootstrap::thread_handoff_dir(&folder, running.thread_id).join(format!("handoff-{}.md", now_ms()));
            state.engine.request_handoff(&running.handle, &path).await.map_err(|e| e.to_string())
        }
        None => Err("its topic folder was not found".to_string()),
    };
    if let Err(why) = written {
        bugs::report(state, BugKind::BootstrapNoHandoff, None, &format!("swap of thread {} kept its worker: no handoff file ({why})", running.thread_id)).await;
        running.status.lock().unwrap().stopping = false;
        let _ = q::set_state(&state.pool, running.worker_id, "warm").await;
        broadcast_state(state, running.thread_id, "warm");
        return Err(SwapError::NoSummary);
    }
    if let Some(engine) = engine
        && let Err(e) = topics_q::set_thread_engine(&state.pool, running.thread_id, engine, now_ms()).await
    {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("engine write failed during swap of thread {}: {e}", running.thread_id)).await;
        running.status.lock().unwrap().stopping = false;
        let _ = q::set_state(&state.pool, running.worker_id, "warm").await;
        broadcast_state(state, running.thread_id, "warm");
        return Err(e.into());
    }
    let _ = state.engine.stop(&running.handle).await;
    mark_dead(state, running).await;
    broadcast_state(state, running.thread_id, "cold");
    Ok(())
}

pub const SWAP_TEXT: &str = "Restarted from a summary";

async fn mark_swap(state: &AppState, running: &Running) {
    let context = crate::services::live::context_tokens(state, running).await;
    let session = running.status.lock().unwrap().session_id.clone();
    let tokens = (context > 0).then_some(context);
    let body = json!({"kind": "swap", "text": SWAP_TEXT, "session_id": session, "context_tokens": tokens, "engine": running.engine});
    if let Err(e) = conversation::append(state, Append { thread_id: running.thread_id, kind: "marker", role: "system", body, internal: false, source_uuid: None, ts: None }).await {
        bugs::report(state, BugKind::DbWriteFailed, None, &format!("swap marker write failed: {e}")).await;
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
        if running.status.lock().unwrap().session_id.as_deref() == Some(session.as_str()) {
            return Err(ServiceError::Conflict("the thread already runs that session".into()));
        }
        stop_without_handoff(state, &running).await;
    }
    start_worker_inner(state, &thread, Some(session)).await.map(|_| ())
}

pub async fn retire_thread(state: &AppState, thread_id: i64) {
    if let Err(e) = stop_thread(state, thread_id).await {
        tracing::warn!(error = %e, thread_id, "the worker was not retired");
    }
}

pub async fn stop_thread(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    match state.workers.get(thread_id) {
        Some(running) => Ok(swap(state, &running).await?),
        None => Ok(()),
    }
}

pub fn not_stopped(who: &str, e: ServiceError) -> ServiceError {
    match e {
        ServiceError::Conflict(why) => ServiceError::Conflict(format!("{who} could not be stopped: {why}")),
        e => e,
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct SweepReport {
    pub died: usize,
    pub orphans: usize,
    pub stuck: usize,
    pub undelivered: usize,
    pub swapped: usize,
}

async fn died_context(state: &AppState, worker_id: i64, cause: &str) -> bugs::BugContext {
    let mut context = bugs::BugContext::default().with("cause", cause);
    let Ok(Some(row)) = q::get(&state.pool, worker_id).await else { return context };
    context = context.with("worker_id", row.id).with("thread_id", row.thread_id).with("tmux", &row.tmux_name).with("engine", &row.engine).with("worker_state", &row.state);
    if let Some(session) = &row.session_id {
        context = context.with("session", session);
    }
    if let Ok(Some(thread)) = topics_q::get_thread(&state.pool, row.thread_id).await
        && let Ok(Some(topic)) = topics_q::get_topic(&state.pool, thread.topic_id).await
    {
        context = context.with("topic", format!("{} (id {})", topic.name, topic.id));
    }
    if let Ok(Some(kind)) = events_q::last_event_kind(&state.pool, row.thread_id).await {
        context = context.with("last_event", kind);
    }
    context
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

pub async fn rebuild(state: &AppState) -> ServiceResult<()> {
    let mut pumps = Vec::new();
    let mut rxs = Vec::new();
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
            let context = if mid_turn { Some(died_context(state, row.id, cause).await) } else { None };
            if let Err(e) = set_dead(state, row.id).await {
                tracing::warn!(worker = row.id, error = %e, "gone worker not marked dead");
            }
            if let Some(context) = context {
                bugs::report_with(state, BugKind::WorkerDied, None, &format!("worker {} was mid-turn when nier restarted and is gone", row.id), context).await;
            }
            continue;
        };
        let cwd = std::path::PathBuf::from(&topic.folder);
        let handle = state.engine.attach(&row.tmux_name, &cwd, row.session_id.as_deref()).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
        let rx = state.engine.events(&handle).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
        let running = Running::new(row.id, row.thread_id, &row.engine, handle, now_ms(), row.session_id.is_some());
        running.status.lock().unwrap().session_id = row.session_id.clone();
        state.workers.insert(running.clone());
        if let Err(e) = q::set_state(&state.pool, row.id, "warm").await {
            tracing::warn!(worker = row.id, error = %e, "re-attached worker state not saved");
        }
        pumps.push(running);
        rxs.push(rx);
        broadcast_state(state, row.thread_id, "warm");
    }
    for (running, rx) in pumps.into_iter().zip(rxs) {
        spawn_pump(state.clone(), running, rx);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{APP_LABEL, INTERNAL_MARKER};

    #[test]
    fn the_persons_words_come_first_then_nier_notes_under_the_label_in_one_message() {
        assert_eq!(message_parts("go on", None, &[]), "go on");
        let sent = message_parts("Answer to question #4: Oui", Some("My answers in Nier:\n- Item #2: Done"), &["Question #4 was: \"Delete it?\"", "The items the person's answers refer to:\n- Item #2"]);
        assert_eq!(sent, format!("Answer to question #4: Oui\n\nMy answers in Nier:\n- Item #2: Done\n\n{APP_LABEL}\nQuestion #4 was: \"Delete it?\"\n\nThe items the person's answers refer to:\n- Item #2"));
        assert!(crate::engine::claude_code::adapter::typed(&sent));
    }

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
        assert!(t.observe(&EngineEventKind::ToolCall { id: "1".into(), name: "Write".into(), input: Value::Null }));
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
