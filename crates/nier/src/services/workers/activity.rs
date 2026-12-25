use crate::AppState;
use crate::util::text::clip_chars;
use crate::db::events as events_q;
use crate::error::{ServiceError, ServiceResult};
use crate::services::model::turn::is_shell;
use crate::services::stream::StreamMsg;
use crate::services::workers::Running;
use serde_json::Value;

const OUT_TAIL_LINES: usize = 5;
const MAX_TOOLS: usize = 30;
pub const BG_RESULT_PREFIX: &str = "Command was manually backgrounded by user with ID: ";
pub const BG_START_PREFIX: &str = "Command running in background with ID: ";

pub const BG_MOVED_MARK: &str = "was moved to the background (ID: ";
pub const MONITOR_PREFIX: &str = "Monitor started (task ";

pub fn background_id(content: &str) -> Option<String> {
    let rest = content
        .strip_prefix(BG_RESULT_PREFIX)
        .or_else(|| content.strip_prefix(BG_START_PREFIX))
        .or_else(|| content.strip_prefix(MONITOR_PREFIX))
        .or_else(|| content.starts_with("Command did not complete").then(|| content.find(BG_MOVED_MARK).map(|i| &content[i + BG_MOVED_MARK.len()..])).flatten())?;
    let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    (!id.is_empty()).then_some(id)
}

pub fn stopped_id(content: &str) -> Option<String> {
    let t = content.trim();
    if let Some(rest) = t.strip_prefix("Successfully killed shell: ") {
        let id: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
        return (!id.is_empty()).then_some(id);
    }
    let v: Value = serde_json::from_str(t).ok()?;
    let msg = v.get("message").and_then(Value::as_str)?;
    if !msg.starts_with("Successfully stopped task") {
        return None;
    }
    v.get("task_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

pub fn notification_drift(text: &str) -> bool {
    let t = text.trim();
    t.starts_with("<task-notification>") && t.contains("</task-notification>") && !(t.contains("<task-id>") && (t.contains("<status>") || t.contains("<event>") || t.contains(" is working again: ")))
}

pub fn notification_done(text: &str) -> Option<String> {
    let t = text.trim();
    if !t.starts_with("<task-notification>") {
        return None;
    }
    let tag = |name: &str| {
        let open = format!("<{name}>");
        let start = t.find(&open)? + open.len();
        let end = t[start..].find(&format!("</{name}>"))? + start;
        Some(t[start..end].trim().to_string())
    };
    if let Some(status) = tag("status") {
        return (status != "running").then(|| tag("task-id")).flatten();
    }
    let event = tag("event")?;
    event.starts_with("[Monitor expired").then(|| tag("task-id")).flatten()
}

#[derive(Clone, Debug, Default)]
pub struct ToolAct {
    pub id: String,
    pub name: String,
    pub arg: String,
    pub res: String,
    pub out: Vec<String>,
    pub running: bool,
    pub background: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TurnState {
    pub started: i64,
    pub tokens: i64,
    pub tools: Vec<ToolAct>,
}

pub use crate::services::model::activity::{ActivityTool, ActivityView, CatchUpProgress};

pub const CATCHING_UP: &str = "Catching up";

fn first_str<'a>(input: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter().find_map(|k| input.get(*k).and_then(Value::as_str)).unwrap_or("")
}

pub fn tool_arg(name: &str, input: &Value) -> String {
    let arg = match name {
        "Bash" | "PowerShell" => first_str(input, &["command"]),
        "Read" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => first_str(input, &["file_path", "notebook_path"]),
        "Grep" | "Glob" => first_str(input, &["pattern"]),
        "WebFetch" => first_str(input, &["url"]),
        "WebSearch" => first_str(input, &["query"]),
        "Agent" | "Task" => first_str(input, &["description", "prompt"]),
        _ => first_str(input, &["command", "file_path", "pattern", "query", "url", "description", "prompt", "text"]),
    };
    clip_chars(arg.lines().next().unwrap_or(""), 120)
}

pub fn verb_for(name: &str, input: &Value) -> String {
    let arg = tool_arg(name, input);
    let short = clip_chars(&arg, 60);
    let with = |verb: &str| if short.is_empty() { verb.to_string() } else { format!("{verb} {short}") };
    match name {
        "Bash" | "PowerShell" => with("Running"),
        "Read" => with("Reading"),
        "Edit" | "MultiEdit" | "NotebookEdit" => with("Editing"),
        "Write" => with("Writing"),
        "Grep" => with("Searching"),
        "Glob" => with("Finding"),
        "WebFetch" => with("Fetching"),
        "WebSearch" => with("Searching the web for"),
        "Agent" | "Task" => with("Running agent"),
        other if other.starts_with("mcp__") => with(&format!("Calling {}", other.rsplit("__").next().unwrap_or(other))),
        other => with(&format!("Using {other}")),
    }
}

pub const WAITING_VERB: &str = "Waiting for your answer";

pub fn result_summary(content: &str) -> String {
    let lines = content.lines().filter(|l| !l.is_empty()).count();
    match lines {
        0 => "no output".into(),
        1 => clip_chars(content.trim(), 40),
        n => format!("{n} lines"),
    }
}

pub fn out_tail(content: &str) -> Vec<String> {
    let lines: Vec<&str> = content.lines().collect();
    lines[lines.len().saturating_sub(OUT_TAIL_LINES)..].iter().map(|l| clip_chars(l, 200)).collect()
}

impl TurnState {
    pub fn start(&mut self, now: i64) {
        *self = TurnState { started: now, tokens: 0, tools: Vec::new() };
    }

    pub fn tool_call(&mut self, id: &str, name: &str, input: &Value) {
        if self.tools.len() >= MAX_TOOLS {
            self.tools.remove(0);
        }
        self.tools.push(ToolAct { id: id.into(), name: name.into(), arg: tool_arg(name, input), res: String::new(), out: Vec::new(), running: true, background: input.get("run_in_background").and_then(Value::as_bool) == Some(true) });
    }

    pub fn tool_result(&mut self, id: &str, content: &str) {
        if let Some(t) = self.tools.iter_mut().find(|t| t.id == id) {
            t.running = false;
            if is_shell(&t.name) && content.starts_with(BG_RESULT_PREFIX) {
                t.background = true;
            }
            t.res = result_summary(content);
            t.out = out_tail(content);
        }
    }

    pub fn verb(&self) -> String {
        match self.tools.iter().rev().find(|t| t.running) {
            Some(t) if crate::services::model::turn::asks_person(&t.name, &Value::Null) => WAITING_VERB.into(),
            Some(t) => {
                let input = serde_json::json!({"command": t.arg, "file_path": t.arg, "pattern": t.arg, "url": t.arg, "query": t.arg, "description": t.arg});
                verb_for(&t.name, &input)
            }
            None => "Thinking".into(),
        }
    }
}

pub async fn build(state: &AppState, running: &Running) -> ServiceResult<ActivityView> {
    let (working, turn, catch_up) = running.read(|s| (s.working, s.turn.clone(), s.catch_up.clone()));
    let now = crate::db::now_ms();
    let queued = events_q::count_undelivered(&state.pool, running.thread_id, i64::MAX).await?;
    if let Some(c) = catch_up {
        return Ok(ActivityView {
            thread_id: running.thread_id,
            running: true,
            verb: CATCHING_UP.into(),
            started: c.started,
            elapsed_ms: (now - c.started).max(0),
            tokens: 0,
            tools: Vec::new(),
            queued,
            catch_up: Some(CatchUpProgress { done: c.offset.saturating_sub(c.restore_until), total: c.until.saturating_sub(c.restore_until) }),
        });
    }
    Ok(ActivityView {
        thread_id: running.thread_id,
        running: working,
        verb: if working { turn.verb() } else { String::new() },
        started: turn.started,
        elapsed_ms: if working && turn.started > 0 { (now - turn.started).max(0) } else { 0 },
        tokens: turn.tokens,
        tools: turn.tools.iter().map(|t| ActivityTool { id: t.id.clone(), name: t.name.clone(), arg: t.arg.clone(), res: t.res.clone(), out: t.out.clone(), running: t.running, background: t.background }).collect(),
        queued,
        catch_up: None,
    })
}

pub async fn get(state: &AppState, thread_id: i64) -> ServiceResult<Option<ActivityView>> {
    crate::db::topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let Some(running) = state.workers.get(thread_id) else { return Ok(None) };
    let view = build(state, &running).await?;
    Ok(view.running.then_some(view))
}

pub async fn publish(state: &AppState, running: &Running) {
    if let Ok(view) = build(state, running).await {
        state.bus.send(StreamMsg::Activity(view));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn monitor_events_are_not_drift() {
        let ev = "<task-notification>\n<task-id>b5</task-id>\n<summary>Monitor event</summary>\n<event>ok</event>\n</task-notification>";
        assert!(!notification_drift(ev));
        assert_eq!(notification_done(ev), None);
        let expired = "<task-notification>\n<task-id>b8</task-id>\n<summary>Monitor event: \"x\"</summary>\n<event>[Monitor expired after 30m with 2 events delivered. Re-arm it if you still need the watch.]</event>\n</task-notification>";
        assert_eq!(notification_done(expired).as_deref(), Some("b8"));
        let done = "<task-notification><task-id>b6</task-id><status>completed</status></task-notification>";
        assert!(!notification_drift(done));
        assert!(notification_drift("<task-notification><summary>x</summary><event>y</event></task-notification>"));
        assert!(notification_drift("<task-notification><task-id>b7</task-id><summary>x</summary></task-notification>"));
        let again = "<task-notification>\n<task-id>a1</task-id>\n<summary>Agent \"Try it\" is working again: another agent (a2) sent it a message after it had stopped</summary>\n<note>You will get its report.</note>\n</task-notification>";
        assert!(!notification_drift(again));
        assert_eq!(notification_done(again), None);
    }

    #[test]
    fn stopped_tasks_are_recognised() {
        let r = r#"{"message":"Successfully stopped task: b1jadk9dp (while pgrep ...)","task_id":"b1jadk9dp","task_type":"local_bash"}"#;
        assert_eq!(stopped_id(r).as_deref(), Some("b1jadk9dp"));
        assert_eq!(stopped_id("Successfully killed shell: b7 (sleep 9)").as_deref(), Some("b7"));
        assert_eq!(stopped_id(r#"{"message":"Task not found","task_id":"b1"}"#), None);
        assert_eq!(stopped_id("ok"), None);
    }

    #[test]
    fn background_ids_come_from_every_wording() {
        assert_eq!(background_id("Command running in background with ID: b1. Output").as_deref(), Some("b1"));
        assert_eq!(background_id("Command was manually backgrounded by user with ID: b2. x").as_deref(), Some("b2"));
        assert_eq!(background_id("Command did not complete within its 120s timeout and was moved to the background (ID: b3). Output").as_deref(), Some("b3"));
        assert_eq!(background_id("Monitor started (task b4, expires in 30m)").as_deref(), Some("b4"));
        assert_eq!(background_id("ok was moved to the background (ID: b5)"), None);
    }

    #[test]
    fn a_running_question_waits_for_the_person() {
        let mut t = TurnState::default();
        t.start(1);
        t.tool_call("q", "AskUserQuestion", &json!({"questions": []}));
        assert_eq!(t.verb(), WAITING_VERB);
        t.tool_result("q", "answered");
        assert_eq!(t.verb(), "Thinking");
    }

    #[test]
    fn background_bash_is_marked() {
        let mut t = TurnState::default();
        t.start(1);
        t.tool_call("1", "Bash", &json!({"command": "sleep 60", "run_in_background": true}));
        t.tool_call("2", "Bash", &json!({"command": "sleep 70"}));
        t.tool_call("3", "Bash", &json!({"command": "ls"}));
        assert!(t.tools[0].background && !t.tools[1].background && !t.tools[2].background);
        t.tool_result("2", &format!("{BG_RESULT_PREFIX} with ID: abc"));
        t.tool_result("3", "a b");
        assert!(t.tools[1].background && !t.tools[1].running);
        assert!(!t.tools[2].background);
    }

    #[test]
    fn verbs_follow_the_last_running_tool() {
        assert_eq!(verb_for("Bash", &json!({"command": "cargo test --all"})), "Running cargo test --all");
        assert_eq!(verb_for("Read", &json!({"file_path": "src/x.rs"})), "Reading src/x.rs");
        assert_eq!(verb_for("Edit", &json!({"file_path": "a.rs"})), "Editing a.rs");
        assert_eq!(verb_for("Grep", &json!({"pattern": "todo"})), "Searching todo");
        assert_eq!(verb_for("mcp__nier__signal", &json!({"text": "hi"})), "Calling signal hi");
        assert_eq!(verb_for("Weird", &json!({})), "Using Weird");
        assert_eq!(verb_for("Bash", &json!({"command": "x".repeat(100)})).len(), "Running ".len() + 63);
    }

    #[test]
    fn turn_tracks_tools_tokens_and_thinking() {
        let mut t = TurnState::default();
        t.start(1000);
        assert_eq!(t.verb(), "Thinking");
        t.tool_call("1", "Bash", &json!({"command": "ls"}));
        t.tool_call("2", "Read", &json!({"file_path": "a"}));
        assert_eq!(t.verb(), "Reading a");
        t.tool_result("2", "one\ntwo\nthree\nfour\nfive\nsix\nseven");
        assert_eq!(t.verb(), "Running ls");
        assert_eq!(t.tools[1].res, "7 lines");
        assert_eq!(t.tools[1].out, vec!["three", "four", "five", "six", "seven"]);
        t.tool_result("1", "");
        assert_eq!(t.verb(), "Thinking");
        t.start(2000);
        assert!(t.tools.is_empty() && t.started == 2000);
    }
}
