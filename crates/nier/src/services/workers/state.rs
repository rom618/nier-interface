use crate::engine::EngineEventKind;
use crate::services::live::WorkerMeta;
use crate::util::text::clip_bytes_cut;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub(super) const INTERRUPT_NOTICE: &str = "[Request interrupted by user";
pub(super) const COMPACT_TIMEOUT_MS: i64 = 10 * 60_000;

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
        if let EngineEventKind::HarnessText { text } = kind
            && crate::engine::claude_code::transcript::command_text(text).is_some()
        {
            self.active = false;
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

/// A re-attached worker reading what its transcript gained while Nier was away: the first `restore_until` bytes only rebuild the state, the rest is stored normally up to `until`.
#[derive(Clone, Debug, PartialEq)]
pub struct CatchUp {
    pub started: i64,
    pub restore_until: u64,
    pub until: u64,
    pub offset: u64,
    pub events: u64,
    pub published: i64,
    pub last_reply: Option<crate::services::model::turn::TurnReply>,
}

impl CatchUp {
    pub fn restoring(&self) -> bool {
        self.offset < self.restore_until
    }
}

pub(super) const MAX_BG_SHELLS: usize = 50;

pub(super) const CATCH_UP_PUBLISH_MS: i64 = 1000;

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
    pub hold_through: Option<i64>,
    pub last_activity: i64,
    pub(super) last_activity_write: i64,
    pub last_growth: i64,
    pub tracker: InternalTracker,
    pub stopping: bool,
    pub stuck_reported: bool,
    pub lines_seen: u64,
    pub lines_at_turn_end: u64,
    pub session_saved: bool,
    pub session_id: Option<String>,
    pub context_tokens: i64,
    pub context_exact: bool,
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
    pub reply: crate::services::model::turn::TurnReply,
    pub catch_up: Option<CatchUp>,
    pub store_failed: bool,
}

impl Status {
    pub fn catching_up(&self) -> bool {
        self.catch_up.is_some()
    }

    pub fn restoring(&self) -> bool {
        self.catch_up.as_ref().is_some_and(CatchUp::restoring)
    }

    pub(super) fn new(now: i64, session_saved: bool) -> Self {
        Self {
            bg_shells: Vec::new(),
            bash_cmds: HashMap::new(),
            working: false,
            open_tools: HashSet::new(),
            tools_idle_since: 0,
            fg_bash: HashMap::new(),
            bg_confirmed: 0,
            awaiting_bootstrap: false,
            hold_through: None,
            last_activity: now,
            last_activity_write: 0,
            last_growth: now,
            tracker: InternalTracker::default(),
            stopping: false,
            stuck_reported: false,
            lines_seen: 0,
            lines_at_turn_end: 0,
            session_saved,
            session_id: None,
            context_tokens: 0,
            context_exact: false,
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
            catch_up: None,
            store_failed: false,
        }
    }
}

#[derive(Default)]
pub struct Effects {
    pub internal: bool,
    pub working_changed: Option<bool>,
    pub task_result: Option<String>,
    pub shells_changed: bool,
    pub drift: Option<(&'static str, String)>,
    pub estimate: bool,
    pub refused: Option<&'static str>,
    pub was_working: bool,
    pub stuck: bool,
    pub compact_timeout: bool,
    pub restart: bool,
    pub activity_due: bool,
    pub reply: Option<crate::services::model::turn::TurnReply>,
    pub meta_changed: Option<WorkerMeta>,
    pub need_estimate: bool,
    pub caught_up: Option<CatchUp>,
    pub ack: bool,
    pub progress_due: bool,
}

pub enum WorkerEvent<'a> {
    Engine { kind: &'a EngineEventKind, ts: Option<i64> },
    MessageSent,
    SendFailed { was_working: bool },
    AwaitBootstrap(bool),
    BootstrapInterrupted(i64),
    HoldCleared,
    InterruptSettled,
    CompactRequested,
    CompactFailed,
    SwapBegin,
    SwapAborted,
    StopBegin,
    SweepTick { waiting_on_user: bool, disk_full: bool, stuck_secs: i64 },
    RestartWanted(bool),
    RestartTaken,
    TurnClosed,
    SessionSaved(String),
    SessionRestored(Option<String>),
    ActivityDue,
    ReplyStored(i64),
    ReplyTaken,
    Growth,
    Warmed { ok: bool },
    WarmPaused(bool),
    MetaSet { meta: WorkerMeta, guards: bool, context_tokens: i64 },
    MetaRefresh { engine: &'a str, guards: bool, context_tokens: i64 },
    EstimateCache { meta: &'a mut WorkerMeta, guards: bool, context_tokens: i64 },
    CatchUpBegan { restore_until: u64, until: u64 },
    Followed { offset: u64 },
    CaughtUp,
    StoreFailed,
}

impl Status {
    pub fn turn_open_in_transcript(&self) -> bool {
        self.lines_seen > self.lines_at_turn_end
    }
}

pub fn label(s: &Status) -> &'static str {
    if s.stopping {
        "stopping"
    } else if s.working {
        "working"
    } else {
        "warm"
    }
}

pub fn transition(s: &mut Status, ev: WorkerEvent, now: i64) -> Effects {
    let mut fx = Effects::default();
    match ev {
        WorkerEvent::Engine { kind, ts } => engine_event(s, kind, ts, now, &mut fx),
        ev @ (WorkerEvent::CatchUpBegan { .. } | WorkerEvent::Followed { .. } | WorkerEvent::CaughtUp | WorkerEvent::StoreFailed) => catch_up_event(s, ev, now, &mut fx),
        WorkerEvent::MessageSent => {
            fx.was_working = s.working;
            if !s.working {
                s.turn.start(now);
                s.reply.start(now);
            }
            s.working = true;
            s.turn_open = true;
            s.last_activity = now;
            s.last_growth = now;
            s.stuck_reported = false;
        }
        WorkerEvent::SendFailed { was_working } => {
            if !was_working {
                s.working = false;
            }
        }
        WorkerEvent::AwaitBootstrap(on) => s.awaiting_bootstrap = on,
        WorkerEvent::BootstrapInterrupted(id) => s.hold_through = Some(id),
        WorkerEvent::HoldCleared => s.hold_through = None,
        WorkerEvent::InterruptSettled => {
            s.awaiting_bootstrap = false;
            s.working = false;
            s.open_tools.clear();
            s.fg_bash.clear();
            s.lines_at_turn_end = s.lines_seen;
        }
        WorkerEvent::CompactRequested => {
            if s.compacting_since.is_some() {
                fx.refused = Some("the conversation is already being compacted");
            } else {
                s.compacting_since = Some(now);
            }
        }
        WorkerEvent::CompactFailed => s.compacting_since = None,
        WorkerEvent::SwapBegin => swap_begin(s, &mut fx),
        WorkerEvent::SwapAborted => s.stopping = false,
        WorkerEvent::StopBegin => s.stopping = true,
        WorkerEvent::SweepTick { waiting_on_user, disk_full, stuck_secs } => sweep_tick(s, waiting_on_user, disk_full, stuck_secs, now, &mut fx),
        WorkerEvent::RestartWanted(on) => s.restart_pending = on,
        WorkerEvent::RestartTaken => fx.restart = std::mem::take(&mut s.restart_pending),
        WorkerEvent::TurnClosed => s.turn_open = false,
        WorkerEvent::SessionSaved(session) => {
            s.session_saved = true;
            s.session_id = Some(session);
        }
        WorkerEvent::SessionRestored(session) => s.session_id = session,
        WorkerEvent::ActivityDue => {
            fx.activity_due = now - s.last_activity_write >= ACTIVITY_WRITE_MS;
            if fx.activity_due {
                s.last_activity_write = now;
            }
        }
        WorkerEvent::ReplyStored(id) => s.reply.event_id = Some(id),
        WorkerEvent::ReplyTaken => {
            fx.reply = Some(std::mem::take(&mut s.reply));
            if let Some(c) = s.catch_up.as_mut().filter(|c| !c.restoring()) {
                c.last_reply = fx.reply.clone();
            }
        }
        WorkerEvent::Growth => s.last_growth = now,
        WorkerEvent::Warmed { ok } => {
            s.last_warm = now;
            s.warm_failed = !ok;
            if ok {
                s.warm_ok_at = now;
            }
        }
        WorkerEvent::WarmPaused(paused) => s.warm_paused = paused,
        meta_ev @ (WorkerEvent::MetaSet { .. } | WorkerEvent::MetaRefresh { .. } | WorkerEvent::EstimateCache { .. }) => meta_event(s, meta_ev, &mut fx),
    }
    fx
}

fn catch_up_event(s: &mut Status, ev: WorkerEvent, now: i64, fx: &mut Effects) {
    match ev {
        WorkerEvent::CatchUpBegan { restore_until, until } => s.catch_up = Some(CatchUp { started: now, restore_until, until, offset: 0, events: 0, published: now, last_reply: None }),
        WorkerEvent::Followed { offset } => {
            let restoring = s.restoring();
            if let Some(c) = &mut s.catch_up {
                c.offset = c.offset.max(offset);
                fx.progress_due = now - c.published >= CATCH_UP_PUBLISH_MS;
                if fx.progress_due {
                    c.published = now;
                }
            }
            fx.ack = !s.store_failed && !restoring;
        }
        WorkerEvent::CaughtUp => fx.caught_up = s.catch_up.take(),
        WorkerEvent::StoreFailed => s.store_failed = true,
        _ => {}
    }
}

fn swap_begin(s: &mut Status, fx: &mut Effects) {
    fx.refused = if s.stopping {
        Some("the worker is already stopping")
    } else if s.working || !s.open_tools.is_empty() {
        Some("the agent is working; try again when it is idle")
    } else if s.bg_shells.iter().any(|b| b.ended.is_none()) {
        Some("a background command is still running; try again when it ends")
    } else {
        None
    };
    if fx.refused.is_none() {
        s.stopping = true;
    }
}

fn sweep_tick(s: &mut Status, waiting_on_user: bool, disk_full: bool, stuck_secs: i64, now: i64, fx: &mut Effects) {
    if waiting_on_user {
        s.last_growth = now;
    }
    fx.stuck = !disk_full && !waiting_on_user && s.working && !s.stuck_reported && now - s.last_growth >= stuck_secs * 1000;
    if fx.stuck {
        s.stuck_reported = true;
    }
    fx.compact_timeout = s.compacting_since.is_some_and(|since| now - since >= COMPACT_TIMEOUT_MS);
    if fx.compact_timeout {
        s.compacting_since = None;
    }
}

fn meta_event(s: &mut Status, ev: WorkerEvent, fx: &mut Effects) {
    match ev {
        WorkerEvent::MetaSet { meta, guards, context_tokens } => {
            let mut meta = meta;
            crate::services::warming::apply_cache_view(s, &mut meta, guards, context_tokens);
            if s.meta.as_ref() != Some(&meta) {
                s.meta = Some(meta.clone());
                fx.meta_changed = Some(meta);
            }
        }
        WorkerEvent::MetaRefresh { engine, guards, context_tokens } => match s.meta.clone() {
            Some(mut meta) => {
                crate::services::warming::apply_cache_view(s, &mut meta, guards, context_tokens);
                if s.meta.as_ref() != Some(&meta) {
                    s.meta = Some(meta.clone());
                    fx.meta_changed = Some(meta);
                }
            }
            None => {
                let mut probe = crate::services::live::estimate_meta(engine, "", "", 0, None);
                crate::services::warming::apply_estimate_cache(s, &mut probe, guards, context_tokens);
                fx.need_estimate = s.estimate_cache != (probe.cache_until, probe.warm_until);
            }
        },
        WorkerEvent::EstimateCache { meta, guards, context_tokens } => {
            crate::services::warming::apply_estimate_cache(s, meta, guards, context_tokens);
            s.estimate_cache = (meta.cache_until, meta.warm_until);
        }
        _ => {}
    }
}

fn tool_call(s: &mut Status, id: &String, name: &String, input: &Value, now: i64) {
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

type ResultOut = (Option<String>, bool, Option<(&'static str, String)>);

fn tool_result(s: &mut Status, tool_use_id: &String, content: &String, is_error: bool, now: i64) -> ResultOut {
    let mut drift = None;
    let mut shells_changed = false;
    let (wants_bg, wants_stop) = (s.expect_bg.remove(tool_use_id), s.expect_stop.remove(tool_use_id));
    if !is_error && wants_bg && crate::services::activity::background_id(content).is_none() {
        drift = Some(("background-start", format!("a background command or monitor result has no background id: {}", clip_bytes_cut(content, 300))));
    }
    if !is_error && wants_stop && crate::services::activity::stopped_id(content).is_none() {
        drift = Some(("background-stop", format!("a stop result names no stopped shell or task: {}", clip_bytes_cut(content, 300))));
    }
    if s.open_tools.remove(tool_use_id) && s.open_tools.is_empty() {
        s.tools_idle_since = now;
    }
    s.fg_bash.remove(tool_use_id);
    let task_result = s.task_calls.remove(tool_use_id).then(|| tool_use_id.clone());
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
    (task_result, shells_changed, drift)
}

fn count_lines(s: &mut Status, kind: &EngineEventKind) {
    if let Some(c) = &mut s.catch_up {
        c.events += 1;
    }
    match kind {
        EngineEventKind::UserText { text } if text.starts_with(INTERRUPT_NOTICE) => s.lines_at_turn_end = s.lines_seen,
        EngineEventKind::TurnEnd => s.lines_at_turn_end = s.lines_seen,
        EngineEventKind::UserText { .. } | EngineEventKind::AssistantText { .. } | EngineEventKind::ToolCall { .. } | EngineEventKind::ToolResult { .. } => s.lines_seen += 1,
        _ => {}
    }
}

/// Once the engine reports its exact context, per-turn usage totals no longer move it.
fn set_context(s: &mut Status, tokens: i64, exact: bool) {
    if exact || !s.context_exact {
        s.context_tokens = tokens;
        s.context_exact |= exact;
    }
}

fn engine_event(s: &mut Status, kind: &EngineEventKind, ts: Option<i64>, now: i64, fx: &mut Effects) {
    let internal = s.tracker.observe(kind);
    let before = s.working;
    let mut task_result = None;
    let mut shells_changed = false;
    let mut drift = None;
    s.last_activity = now;
    s.last_growth = now;
    count_lines(s, kind);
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
        EngineEventKind::ToolCall { id, name, input } => tool_call(s, id, name, input, now),
        EngineEventKind::ToolResult { tool_use_id, content, is_error } => {
            let out = tool_result(s, tool_use_id, content, *is_error, now);
            task_result = out.0;
            shells_changed = out.1;
            drift = out.2;
        }
        EngineEventKind::HarnessText { text } => {
            if crate::services::activity::notification_drift(text) {
                drift = Some(("task-notification", format!("a task notification has no task id or status: {}", clip_bytes_cut(text, 300))));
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
            set_context(s, input + cache_write + cache_read, false);
            s.turn.tokens += output;
        }
        EngineEventKind::ContextWindow { tokens } => s.ctx_window = Some(*tokens),
        EngineEventKind::ContextUsed { tokens } => set_context(s, *tokens, true),
        _ => {}
    }
    fx.internal = internal;
    fx.working_changed = (s.working != before).then_some(s.working);
    fx.task_result = task_result;
    fx.shells_changed = shells_changed;
    fx.drift = drift;
    match kind {
        EngineEventKind::Usage { .. } => {
            s.last_usage = s.last_usage.max(ts.unwrap_or(now));
            fx.estimate = s.meta.is_none();
        }
        EngineEventKind::ContextWindow { .. } | EngineEventKind::ContextUsed { .. } => fx.estimate = s.meta.is_none(),
        _ => {}
    }

    #[test]
    fn the_position_is_not_acknowledged_while_restoring() {
        let mut s = status();
        step(&mut s, WorkerEvent::CatchUpBegan { restore_until: 100, until: 300 }, 10);
        assert!(!step(&mut s, WorkerEvent::Followed { offset: 40 }, 20).ack);
        assert!(!step(&mut s, WorkerEvent::Followed { offset: 100 }, 30).ack, "the marker that ends the restore is still part of it");
        assert!(step(&mut s, WorkerEvent::Followed { offset: 150 }, 40).ack);
    }

    #[test]
    fn only_the_last_turn_ended_in_the_caught_up_range_keeps_its_reply() {
        let mut s = status();
        step(&mut s, WorkerEvent::CatchUpBegan { restore_until: 10, until: 300 }, 10);
        let said = |s: &mut Status, text: &str| {
            step(s, WorkerEvent::Engine { kind: &EngineEventKind::UserText { text: "q".into() }, ts: None }, 20);
            step(s, WorkerEvent::Engine { kind: &EngineEventKind::AssistantText { text: text.into(), message_id: None, stop_reason: Some("end_turn".into()) }, ts: None }, 21);
            step(s, WorkerEvent::ReplyTaken, 22);
        };
        said(&mut s, "restored");
        step(&mut s, WorkerEvent::Followed { offset: 10 }, 30);
        said(&mut s, "first caught up");
        said(&mut s, "last caught up");
        step(&mut s, WorkerEvent::Engine { kind: &EngineEventKind::UserText { text: "open turn".into() }, ts: None }, 40);
        let done = step(&mut s, WorkerEvent::CaughtUp, 50).caught_up.unwrap();
        assert_eq!(done.last_reply.map(|r| r.text), Some("last caught up".to_string()));
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Status {
        Status::new(100, false)
    }

    fn step(s: &mut Status, ev: WorkerEvent, now: i64) -> Effects {
        transition(s, ev, now)
    }

    #[test]
    fn an_interrupted_bootstrap_sets_hold_through_and_leaves_working_alone() {
        let mut s = status();
        s.awaiting_bootstrap = true;
        step(&mut s, WorkerEvent::BootstrapInterrupted(42), 200);
        assert_eq!(s.hold_through, Some(42));
        assert!(!s.working && s.awaiting_bootstrap);
    }

    #[test]
    fn a_turn_end_with_no_new_line_does_not_pass_the_lines_seen_before_a_request() {
        let mut s = status();
        count_lines(&mut s, &EngineEventKind::AssistantText { text: "a".into(), message_id: None, stop_reason: None });
        count_lines(&mut s, &EngineEventKind::TurnEnd);
        let seen = s.lines_seen;
        count_lines(&mut s, &EngineEventKind::TurnEnd);
        assert!(s.lines_at_turn_end <= seen);
        count_lines(&mut s, &EngineEventKind::UserText { text: "prompt".into() });
        count_lines(&mut s, &EngineEventKind::TurnEnd);
        assert!(s.lines_at_turn_end > seen);
    }

    #[test]
    fn clearing_the_hold_forgets_it() {
        let mut s = status();
        step(&mut s, WorkerEvent::BootstrapInterrupted(42), 200);
        step(&mut s, WorkerEvent::HoldCleared, 210);
        assert_eq!(s.hold_through, None);
    }

    #[test]
    fn a_settled_interrupt_ends_the_turn_like_an_interrupt_line() {
        let mut s = status();
        step(&mut s, WorkerEvent::MessageSent, 150);
        s.open_tools.insert("t1".into());
        s.fg_bash.insert("t1".into(), 150);
        s.awaiting_bootstrap = true;
        s.lines_seen = 3;
        step(&mut s, WorkerEvent::InterruptSettled, 200);
        assert!(!s.working && !s.awaiting_bootstrap && s.open_tools.is_empty() && s.fg_bash.is_empty());
        assert!(!s.turn_open_in_transcript());
        assert_eq!(label(&s), "warm");
    }

    #[test]
    fn e3_a_message_sent_makes_the_worker_work_and_a_failed_send_undoes_it() {
        let mut s = status();
        s.stuck_reported = true;
        let fx = step(&mut s, WorkerEvent::MessageSent, 200);
        assert!(!fx.was_working && s.working && s.turn_open && !s.stuck_reported);
        assert_eq!((s.last_activity, s.last_growth), (200, 200));
        assert_eq!(label(&s), "working");
        step(&mut s, WorkerEvent::SendFailed { was_working: false }, 210);
        assert!(!s.working);
        assert_eq!(label(&s), "warm");
        let fx = step(&mut s, WorkerEvent::MessageSent, 220);
        assert!(!fx.was_working);
        let fx = step(&mut s, WorkerEvent::MessageSent, 230);
        assert!(fx.was_working);
        step(&mut s, WorkerEvent::SendFailed { was_working: true }, 240);
        assert!(s.working);
    }

    #[test]
    fn e10_compact_is_refused_while_compacting_and_a_failure_or_timeout_clears_it() {
        let mut s = status();
        assert!(step(&mut s, WorkerEvent::CompactRequested, 200).refused.is_none());
        assert_eq!(s.compacting_since, Some(200));
        let fx = step(&mut s, WorkerEvent::CompactRequested, 210);
        assert_eq!(fx.refused, Some("the conversation is already being compacted"));
        assert_eq!(s.compacting_since, Some(200));
        step(&mut s, WorkerEvent::CompactFailed, 220);
        assert_eq!(s.compacting_since, None);
    }

    #[test]
    fn e13_swap_is_refused_when_stopping_working_with_tools_or_with_a_background_shell() {
        let mut s = status();
        s.working = true;
        assert_eq!(step(&mut s, WorkerEvent::SwapBegin, 200).refused, Some("the agent is working; try again when it is idle"));
        s.working = false;
        s.open_tools.insert("t".into());
        assert_eq!(step(&mut s, WorkerEvent::SwapBegin, 200).refused, Some("the agent is working; try again when it is idle"));
        s.open_tools.clear();
        s.bg_shells.push(BgShell { id: "a".into(), command: "x".into(), started: 1, ended: None });
        assert_eq!(step(&mut s, WorkerEvent::SwapBegin, 200).refused, Some("a background command is still running; try again when it ends"));
        s.bg_shells[0].ended = Some(5);
        assert!(!s.stopping);
        assert!(step(&mut s, WorkerEvent::SwapBegin, 200).refused.is_none());
        assert!(s.stopping);
        assert_eq!(label(&s), "stopping");
        assert_eq!(step(&mut s, WorkerEvent::SwapBegin, 210).refused, Some("the worker is already stopping"));
        step(&mut s, WorkerEvent::SwapAborted, 220);
        assert!(!s.stopping);
    }

    #[test]
    fn e14_a_stop_without_handoff_marks_the_worker_stopping() {
        let mut s = status();
        step(&mut s, WorkerEvent::StopBegin, 200);
        assert!(s.stopping);
        assert_eq!(label(&s), "stopping");
    }

    #[test]
    fn a_skill_command_line_starts_a_turn_of_the_person_after_an_internal_one() {
        let mut t = InternalTracker::default();
        assert!(t.observe(&EngineEventKind::UserText { text: format!("{}\n{} handoff", crate::engine::APP_LABEL, crate::engine::INTERNAL_MARKER) }));
        assert!(t.observe(&EngineEventKind::AssistantText { text: "ok".into(), message_id: None, stop_reason: None }));
        let command = EngineEventKind::HarnessText { text: "<command-message>ping</command-message>\n<command-name>/ping</command-name>\n<command-args>hi</command-args>".into() };
        assert!(!t.observe(&command));
        assert!(!t.observe(&EngineEventKind::AssistantText { text: "pong".into(), message_id: None, stop_reason: None }));
        let other = EngineEventKind::HarnessText { text: "<task-notification>x</task-notification>".into() };
        assert!(!t.observe(&other));
    }

    #[test]
    fn the_transcript_shows_a_turn_open_from_a_line_after_the_last_turn_end_or_interrupt() {
        let mut s = status();
        assert!(!s.turn_open_in_transcript());
        step(&mut s, WorkerEvent::MessageSent, 200);
        assert!(!s.turn_open_in_transcript());
        let user = EngineEventKind::UserText { text: "hi".into() };
        step(&mut s, WorkerEvent::Engine { kind: &user, ts: None }, 210);
        assert!(s.turn_open_in_transcript());
        step(&mut s, WorkerEvent::Engine { kind: &EngineEventKind::TurnEnd, ts: None }, 220);
        assert!(!s.turn_open_in_transcript());
        let call = EngineEventKind::ToolCall { id: "t".into(), name: "Bash".into(), input: serde_json::json!({}) };
        step(&mut s, WorkerEvent::Engine { kind: &call, ts: None }, 230);
        assert!(s.turn_open_in_transcript());
        let stop = EngineEventKind::UserText { text: INTERRUPT_NOTICE.into() };
        step(&mut s, WorkerEvent::Engine { kind: &stop, ts: None }, 240);
        assert!(!s.turn_open_in_transcript());
        let said = EngineEventKind::AssistantText { text: "x".into(), message_id: None, stop_reason: None };
        step(&mut s, WorkerEvent::Engine { kind: &said, ts: None }, 250);
        assert!(s.turn_open_in_transcript());
    }

    #[test]
    fn e16_a_working_worker_without_growth_is_stuck_once() {
        let mut s = status();
        s.working = true;
        let tick = |disk_full, waiting_on_user| WorkerEvent::SweepTick { waiting_on_user, disk_full, stuck_secs: 10 };
        assert!(!step(&mut s, tick(false, false), 5_000).stuck);
        assert!(step(&mut s, tick(false, false), 11_000).stuck);
        assert!(s.stuck_reported);
        assert!(!step(&mut s, tick(false, false), 130_000).stuck);
    }

    #[test]
    fn e16_a_full_disk_or_a_waiting_question_is_never_stuck_and_a_question_resets_growth() {
        let mut s = status();
        s.working = true;
        assert!(!step(&mut s, WorkerEvent::SweepTick { waiting_on_user: false, disk_full: true, stuck_secs: 10 }, 500_000).stuck);
        assert!(!s.stuck_reported);
        assert!(!step(&mut s, WorkerEvent::SweepTick { waiting_on_user: true, disk_full: false, stuck_secs: 10 }, 500_000).stuck);
        assert_eq!(s.last_growth, 500_000);
        let mut idle = status();
        assert!(!step(&mut idle, WorkerEvent::SweepTick { waiting_on_user: false, disk_full: false, stuck_secs: 10 }, 500_000).stuck);
    }

    #[test]
    fn e17_a_compact_without_a_boundary_times_out_once() {
        let mut s = status();
        s.compacting_since = Some(1000);
        let tick = WorkerEvent::SweepTick { waiting_on_user: false, disk_full: false, stuck_secs: 10 };
        assert!(!step(&mut s, tick, 1000 + COMPACT_TIMEOUT_MS - 1).compact_timeout);
        let tick = WorkerEvent::SweepTick { waiting_on_user: false, disk_full: false, stuck_secs: 10 };
        assert!(step(&mut s, tick, 1000 + COMPACT_TIMEOUT_MS).compact_timeout);
        assert_eq!(s.compacting_since, None);
    }

    #[test]
    fn e19_a_wanted_restart_is_taken_once_at_the_turn_end() {
        let mut s = status();
        assert!(!step(&mut s, WorkerEvent::RestartTaken, 200).restart);
        step(&mut s, WorkerEvent::RestartWanted(true), 210);
        assert!(step(&mut s, WorkerEvent::RestartTaken, 220).restart);
        assert!(!step(&mut s, WorkerEvent::RestartTaken, 230).restart);
        s.turn_open = true;
        step(&mut s, WorkerEvent::TurnClosed, 240);
        assert!(!s.turn_open);
    }

    #[test]
    fn the_activity_write_is_throttled_to_one_a_second() {
        let mut s = status();
        assert!(step(&mut s, WorkerEvent::ActivityDue, 5_000).activity_due);
        assert!(!step(&mut s, WorkerEvent::ActivityDue, 5_500).activity_due);
        assert!(step(&mut s, WorkerEvent::ActivityDue, 6_000).activity_due);
    }

    #[test]
    fn session_reply_and_warm_events_store_their_data() {
        let mut s = status();
        step(&mut s, WorkerEvent::SessionSaved("abc".into()), 200);
        assert!(s.session_saved && s.session_id.as_deref() == Some("abc"));
        step(&mut s, WorkerEvent::SessionRestored(None), 210);
        assert_eq!(s.session_id, None);
        step(&mut s, WorkerEvent::ReplyStored(7), 220);
        let fx = step(&mut s, WorkerEvent::ReplyTaken, 230);
        assert_eq!(fx.reply.map(|r| r.event_id), Some(Some(7)));
        assert_eq!(s.reply.event_id, None);
        step(&mut s, WorkerEvent::Warmed { ok: true }, 300);
        assert_eq!((s.last_warm, s.warm_ok_at, s.warm_failed), (300, 300, false));
        step(&mut s, WorkerEvent::Warmed { ok: false }, 400);
        assert_eq!((s.last_warm, s.warm_ok_at, s.warm_failed), (400, 300, true));
        step(&mut s, WorkerEvent::WarmPaused(true), 410);
        assert!(s.warm_paused);
        step(&mut s, WorkerEvent::Growth, 420);
        assert_eq!(s.last_growth, 420);
    }

    #[test]
    fn a_usage_event_keeps_the_newest_timestamp_and_asks_for_an_estimate_without_meta() {
        let mut s = status();
        let usage = EngineEventKind::Usage { model: "m".into(), input: 1, cache_write: 0, cache_read: 0, output: 0, message_id: "x".into() };
        let fx = step(&mut s, WorkerEvent::Engine { kind: &usage, ts: Some(900) }, 500);
        assert!(fx.estimate);
        assert_eq!(s.last_usage, 900);
        step(&mut s, WorkerEvent::Engine { kind: &usage, ts: Some(300) }, 600);
        assert_eq!(s.last_usage, 900);
    }

    #[test]
    fn once_the_context_is_reported_a_usage_event_no_longer_moves_it() {
        let mut s = status();
        let used = EngineEventKind::ContextUsed { tokens: 90753 };
        let usage = EngineEventKind::Usage { model: "m".into(), input: 77787, cache_write: 0, cache_read: 765349, output: 1765, message_id: "x".into() };
        step(&mut s, WorkerEvent::Engine { kind: &usage, ts: None }, 100);
        assert_eq!(s.context_tokens, 843136);
        step(&mut s, WorkerEvent::Engine { kind: &used, ts: None }, 110);
        step(&mut s, WorkerEvent::Engine { kind: &usage, ts: None }, 120);
        assert_eq!(s.context_tokens, 90753);
    }

    #[test]
    fn a_catch_up_restores_until_the_marker_and_ends_on_its_own_event() {
        let mut s = status();
        assert!(step(&mut s, WorkerEvent::Followed { offset: 5 }, 200).ack && !s.catching_up());
        step(&mut s, WorkerEvent::CatchUpBegan { restore_until: 100, until: 300 }, 210);
        assert!(s.catching_up() && s.restoring());
        step(&mut s, WorkerEvent::Engine { kind: &EngineEventKind::TurnEnd, ts: None }, 220);
        step(&mut s, WorkerEvent::Followed { offset: 100 }, 230);
        assert!(s.catching_up() && !s.restoring());
        step(&mut s, WorkerEvent::Followed { offset: 50 }, 240);
        assert_eq!(s.catch_up.as_ref().map(|c| (c.offset, c.events)), Some((100, 1)), "the offset never goes back");
        let fx = step(&mut s, WorkerEvent::CaughtUp, 250);
        assert_eq!(fx.caught_up.map(|c| (c.started, c.until)), Some((210, 300)));
        assert!(!s.catching_up());
    }

    #[test]
    fn the_catch_up_progress_is_due_once_a_second() {
        let mut s = status();
        step(&mut s, WorkerEvent::CatchUpBegan { restore_until: 0, until: 100 }, 10_000);
        let due: Vec<bool> = [10_200, 10_900, 11_000, 11_300, 12_100, 12_150].iter().enumerate().map(|(i, t)| step(&mut s, WorkerEvent::Followed { offset: i as u64 + 1 }, *t).progress_due).collect();
        assert_eq!(due, [false, false, true, false, true, false]);
        assert!(!step(&mut status(), WorkerEvent::Followed { offset: 1 }, 99_999).progress_due, "outside a catch-up there is no progress");
    }

    #[test]
    fn a_failed_write_stops_the_position_from_being_saved_for_good() {
        let mut s = status();
        assert!(step(&mut s, WorkerEvent::Followed { offset: 10 }, 200).ack);
        step(&mut s, WorkerEvent::StoreFailed, 210);
        assert!(!step(&mut s, WorkerEvent::Followed { offset: 20 }, 220).ack);
        assert!(!step(&mut s, WorkerEvent::Followed { offset: 30 }, 230).ack);
    }}
