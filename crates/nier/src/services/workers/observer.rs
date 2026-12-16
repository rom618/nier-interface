use crate::AppState;
use crate::db::workers::{self as q};
use crate::db::now_ms;
use crate::engine::{EngineEvent, EngineEventKind};
use crate::services::bugs::{self, BugKind};
use crate::services::conversation::{self, Append};
use crate::services::stream::StreamMsg;
use crate::util::text::clip_bytes_cut;
use serde_json::{Value, json};
use std::sync::Arc;
use super::*;

pub(super) const INTERRUPT_NOTICE: &str = "[Request interrupted by user";

pub(super) const MAX_TOOL_RESULT_BYTES: usize = 20_000;

pub(super) fn spawn_pump(state: AppState, running: Arc<Running>, mut rx: tokio::sync::mpsc::Receiver<EngineEvent>) {
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            handle_event(&state, &running, event).await;
        }
    });
}

pub(super) struct Observed {
    internal: bool,
    working_changed: Option<bool>,
    tasks_changed: bool,
    shells_changed: bool,
    drift: Option<(&'static str, String)>,
}

pub(super) fn observe(running: &Running, kind: &EngineEventKind, now: i64) -> Observed {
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
                drift = Some(("background-start", format!("a background command or monitor result has no background id: {}", clip_bytes_cut(content, 300))));
            }
            if !is_error && wants_stop && crate::services::activity::stopped_id(content).is_none() {
                drift = Some(("background-stop", format!("a stop result names no stopped shell or task: {}", clip_bytes_cut(content, 300))));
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
            s.context_tokens = input + cache_write + cache_read;
            s.turn.tokens += output;
        }
        EngineEventKind::ContextWindow { tokens } => s.ctx_window = Some(*tokens),
        _ => {}
    }
    Observed { internal, working_changed: (s.working != before).then_some(s.working), tasks_changed, shells_changed, drift }
}

pub(super) async fn handle_event(state: &AppState, running: &Running, event: EngineEvent) {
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
            body: json!({"tool_use_id": tool_use_id, "content": clip_bytes_cut(content, MAX_TOOL_RESULT_BYTES), "is_error": is_error}),
            internal: observed.internal,
            source_uuid: uuid,
            ts: event.ts,
        }),
        EngineEventKind::ShellOutput { stdout, stderr, cwd } => Some(Append {
            thread_id,
            kind: "shell_output",
            role: "tool",
            body: json!({"stdout": clip_bytes_cut(stdout, MAX_TOOL_RESULT_BYTES), "stderr": clip_bytes_cut(stderr, MAX_TOOL_RESULT_BYTES), "cwd": cwd}),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::WorkerHandle;
    use crate::services::activity::{BG_RESULT_PREFIX, BG_START_PREFIX};

    #[derive(Debug, PartialEq)]
    struct Snap {
        working: bool,
        turn_open: bool,
        awaiting_bootstrap: bool,
        stuck_reported: bool,
        open_tools: Vec<String>,
        fg_bash: Vec<String>,
        expect_bg: Vec<String>,
        expect_stop: Vec<String>,
        task_calls: Vec<String>,
        bg_shells: Vec<(String, String, Option<i64>)>,
        bg_confirmed: u64,
        tools_idle_since: i64,
        compacting_since: Option<i64>,
        last_activity: i64,
        last_growth: i64,
        context_tokens: i64,
        ctx_window: Option<i64>,
        last_model: Option<String>,
        skills: Vec<(String, String)>,
    }

    fn sorted(set: impl Iterator<Item = String>) -> Vec<String> {
        let mut v: Vec<String> = set.collect();
        v.sort();
        v
    }

    fn snap(r: &Running) -> Snap {
        let s = r.status.lock().unwrap();
        Snap {
            working: s.working,
            turn_open: s.turn_open,
            awaiting_bootstrap: s.awaiting_bootstrap,
            stuck_reported: s.stuck_reported,
            open_tools: sorted(s.open_tools.iter().cloned()),
            fg_bash: sorted(s.fg_bash.keys().cloned()),
            expect_bg: sorted(s.expect_bg.iter().cloned()),
            expect_stop: sorted(s.expect_stop.iter().cloned()),
            task_calls: sorted(s.task_calls.iter().cloned()),
            bg_shells: s.bg_shells.iter().map(|b| (b.id.clone(), b.command.clone(), b.ended)).collect(),
            bg_confirmed: s.bg_confirmed,
            tools_idle_since: s.tools_idle_since,
            compacting_since: s.compacting_since,
            last_activity: s.last_activity,
            last_growth: s.last_growth,
            context_tokens: s.context_tokens,
            ctx_window: s.ctx_window,
            last_model: s.last_model.clone(),
            skills: s.skills.clone(),
        }
    }

    fn fresh() -> Arc<Running> {
        Running::new(1, 1, "claude-code", WorkerHandle { name: "nier-1".into() }, 100, false)
    }

    fn user(text: &str) -> EngineEventKind {
        EngineEventKind::UserText { text: text.into() }
    }

    fn call(id: &str, name: &str, input: Value) -> EngineEventKind {
        EngineEventKind::ToolCall { id: id.into(), name: name.into(), input }
    }

    fn result(id: &str, content: &str, is_error: bool) -> EngineEventKind {
        EngineEventKind::ToolResult { tool_use_id: id.into(), content: content.into(), is_error }
    }

    #[test]
    fn e4_a_user_line_opens_a_turn_and_clears_the_stuck_flag() {
        let r = fresh();
        r.status.lock().unwrap().stuck_reported = true;
        let o = observe(&r, &user("hello"), 200);
        let s = snap(&r);
        assert!(s.working && s.turn_open && !s.stuck_reported);
        assert_eq!((s.last_activity, s.last_growth), (200, 200));
        assert_eq!(o.working_changed, Some(true));
        assert!(!o.internal);
        let o = observe(&r, &user("again"), 300);
        assert_eq!(o.working_changed, None);
    }

    #[test]
    fn e4_a_user_line_with_the_internal_marker_is_internal() {
        let r = fresh();
        let o = observe(&r, &user(&format!("{} bootstrap", crate::engine::INTERNAL_MARKER)), 200);
        assert!(o.internal);
    }

    #[test]
    fn e5_an_interrupt_notice_ends_the_turn_and_forgets_running_tools() {
        let r = fresh();
        r.status.lock().unwrap().awaiting_bootstrap = true;
        observe(&r, &user("go"), 200);
        observe(&r, &call("t1", "Bash", json!({"command": "sleep 9"})), 210);
        let o = observe(&r, &user("[Request interrupted by user for tool use]"), 220);
        let s = snap(&r);
        assert!(!s.working && s.turn_open && !s.awaiting_bootstrap);
        assert!(s.open_tools.is_empty() && s.fg_bash.is_empty());
        assert_eq!(o.working_changed, Some(false));
    }

    #[test]
    fn e6_an_assistant_text_ends_the_work_unless_it_stops_for_a_tool() {
        let r = fresh();
        observe(&r, &user("go"), 200);
        let tool = EngineEventKind::AssistantText { text: "x".into(), message_id: None, stop_reason: Some("tool_use".into()) };
        let o = observe(&r, &tool, 210);
        assert!(snap(&r).working);
        assert_eq!(o.working_changed, None);
        let end = EngineEventKind::AssistantText { text: "x".into(), message_id: None, stop_reason: Some("end_turn".into()) };
        let o = observe(&r, &end, 220);
        let s = snap(&r);
        assert!(!s.working && s.turn_open);
        assert_eq!(o.working_changed, Some(false));
    }

    #[test]
    fn e7_tool_calls_are_tracked_by_kind() {
        let r = fresh();
        observe(&r, &call("fg", "Bash", json!({"command": "ls"})), 200);
        observe(&r, &call("bg", "Bash", json!({"command": "sleep 1", "run_in_background": true})), 210);
        observe(&r, &call("mon", "Monitor", json!({"description": "watch"})), 220);
        observe(&r, &call("stop", "TaskStop", json!({})), 230);
        observe(&r, &call("task", "TodoWrite", json!({})), 240);
        let s = snap(&r);
        assert!(s.working && s.turn_open);
        assert_eq!(s.open_tools, vec!["bg", "fg", "mon", "stop", "task"]);
        assert_eq!(s.fg_bash, vec!["fg"]);
        assert_eq!(s.expect_bg, vec!["bg", "mon"]);
        assert_eq!(s.expect_stop, vec!["stop"]);
        assert_eq!(s.task_calls, vec!["task"]);
        let st = r.status.lock().unwrap();
        assert_eq!(st.bash_cmds.get("mon").map(String::as_str), Some("monitor: watch"));
        assert_eq!(st.bash_cmds.get("fg").map(String::as_str), Some("ls"));
        assert_eq!(st.fg_bash.get("fg"), Some(&200));
    }

    #[test]
    fn e8_a_result_closes_its_call_and_registers_a_background_shell() {
        let r = fresh();
        observe(&r, &call("a", "Bash", json!({"command": "sleep 1", "run_in_background": true})), 200);
        observe(&r, &call("b", "Read", json!({})), 205);
        let o = observe(&r, &result("a", &format!("{BG_START_PREFIX}sh_1"), false), 210);
        assert!(o.shells_changed && o.drift.is_none() && !o.tasks_changed);
        let s = snap(&r);
        assert_eq!(s.open_tools, vec!["b"]);
        assert_eq!(s.bg_shells, vec![("sh_1".to_string(), "sleep 1".to_string(), None)]);
        assert_eq!(s.tools_idle_since, 0);
        observe(&r, &result("b", "ok", false), 220);
        assert_eq!(snap(&r).tools_idle_since, 220);
        let o = observe(&r, &result("a", &format!("{BG_START_PREFIX}sh_1"), false), 230);
        assert!(!o.shells_changed);
        assert_eq!(snap(&r).bg_shells.len(), 1);
    }

    #[test]
    fn e8_a_manual_background_counts_and_a_stop_result_ends_the_shell() {
        let r = fresh();
        observe(&r, &call("a", "Bash", json!({"command": "make"})), 200);
        observe(&r, &result("a", &format!("{BG_RESULT_PREFIX}sh_2"), false), 210);
        let s = snap(&r);
        assert_eq!(s.bg_confirmed, 1);
        assert!(s.fg_bash.is_empty());
        assert_eq!(s.bg_shells[0].0, "sh_2");
        observe(&r, &call("k", "KillShell", json!({})), 220);
        let o = observe(&r, &result("k", "Successfully killed shell: sh_2", false), 230);
        assert!(o.shells_changed && o.drift.is_none());
        assert_eq!(snap(&r).bg_shells[0].2, Some(230));
    }

    #[test]
    fn e8_wording_drift_is_reported_for_a_start_or_stop_without_an_id() {
        let r = fresh();
        observe(&r, &call("m", "Monitor", json!({"description": "d"})), 200);
        let o = observe(&r, &result("m", "something else", false), 210);
        assert_eq!(o.drift.as_ref().map(|d| d.0), Some("background-start"));
        observe(&r, &call("k", "TaskStop", json!({})), 220);
        let o = observe(&r, &result("k", "nothing", false), 230);
        assert_eq!(o.drift.as_ref().map(|d| d.0), Some("background-stop"));
        observe(&r, &call("e", "Monitor", json!({"description": "d"})), 240);
        let o = observe(&r, &result("e", "failed", true), 250);
        assert!(o.drift.is_none());
    }

    #[test]
    fn e8_a_task_tool_result_reports_a_task_change() {
        let r = fresh();
        observe(&r, &call("t", "TaskCreate", json!({})), 200);
        let o = observe(&r, &result("t", "ok", false), 210);
        assert!(o.tasks_changed);
        assert!(snap(&r).task_calls.is_empty());
    }

    #[test]
    fn e9_a_turn_end_clears_working_and_the_bootstrap_wait() {
        let r = fresh();
        r.status.lock().unwrap().awaiting_bootstrap = true;
        observe(&r, &user("go"), 200);
        let o = observe(&r, &EngineEventKind::TurnEnd, 210);
        let s = snap(&r);
        assert!(!s.working && !s.awaiting_bootstrap && s.turn_open);
        assert_eq!(o.working_changed, Some(false));
    }

    #[test]
    fn e10_compacted_clears_the_compacting_mark() {
        let r = fresh();
        r.status.lock().unwrap().compacting_since = Some(150);
        observe(&r, &EngineEventKind::Compacted, 200);
        assert_eq!(snap(&r).compacting_since, None);
    }

    #[test]
    fn e11_a_finished_notification_ends_the_shell_and_a_malformed_one_is_drift() {
        let r = fresh();
        observe(&r, &call("a", "Bash", json!({"command": "x", "run_in_background": true})), 200);
        observe(&r, &result("a", &format!("{BG_START_PREFIX}sh_3"), false), 210);
        let done = "<task-notification><task-id>sh_3</task-id><status>completed</status></task-notification>";
        let o = observe(&r, &EngineEventKind::HarnessText { text: done.into() }, 220);
        assert!(o.shells_changed && o.drift.is_none());
        assert_eq!(snap(&r).bg_shells[0].2, Some(220));
        let bad = "<task-notification>nothing</task-notification>";
        let o = observe(&r, &EngineEventKind::HarnessText { text: bad.into() }, 230);
        assert_eq!(o.drift.as_ref().map(|d| d.0), Some("task-notification"));
    }

    #[test]
    fn e12_usage_window_and_skills_are_data_only() {
        let r = fresh();
        let usage = EngineEventKind::Usage { model: "m".into(), input: 1, cache_write: 2, cache_read: 3, output: 4, message_id: "m1".into() };
        let o = observe(&r, &usage, 200);
        observe(&r, &EngineEventKind::ContextWindow { tokens: 1000 }, 210);
        observe(&r, &EngineEventKind::Skills { list: vec![("a".into(), "b".into())] }, 220);
        let s = snap(&r);
        assert_eq!((s.context_tokens, s.ctx_window, s.last_model.as_deref()), (6, Some(1000), Some("m")));
        assert_eq!(s.skills, vec![("a".to_string(), "b".to_string())]);
        assert!(!s.working);
        assert_eq!(o.working_changed, None);
        assert_eq!(r.status.lock().unwrap().turn.tokens, 4);
    }

    #[test]
    fn the_background_shell_list_keeps_the_newest_fifty() {
        let r = fresh();
        for n in 0..55 {
            observe(&r, &call(&format!("c{n}"), "Bash", json!({"command": "x", "run_in_background": true})), 200);
            observe(&r, &result(&format!("c{n}"), &format!("{BG_START_PREFIX}s{n}"), false), 201);
        }
        let s = snap(&r);
        assert_eq!(s.bg_shells.len(), 50);
        assert_eq!(s.bg_shells[0].0, "s5");
    }
}
