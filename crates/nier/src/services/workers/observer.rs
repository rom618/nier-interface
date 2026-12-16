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
