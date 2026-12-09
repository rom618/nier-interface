use crate::engine::claude_code::transcript::LineParser;
use crate::engine::{EngineEvent, EngineEventKind};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const INTERRUPTED: &str = "[Request interrupted by user]";

pub const OPT_OUT: &[&str] = &[
    "item/agentMessage/delta",
    "item/reasoning/summaryTextDelta",
    "item/reasoning/summaryPartAdded",
    "item/reasoning/textDelta",
    "item/commandExecution/outputDelta",
    "item/commandExecution/terminalInteraction",
    "item/fileChange/outputDelta",
    "item/fileChange/patchUpdated",
    "item/plan/delta",
    "item/mcpToolCall/progress",
    "command/exec/outputDelta",
    "process/outputDelta",
    "thread/sample/textDelta",
    "turn/diff/updated",
    "remoteControl/status/changed",
    "mcpServer/startupStatus/updated",
    "account/rateLimits/updated",
];

#[derive(Clone, Default)]
pub struct Link {
    pub turn: Arc<Mutex<Option<String>>>,
    pub methods: Arc<Mutex<HashMap<i64, &'static str>>>,
    pub requests: Arc<Mutex<Vec<(Value, String)>>>,
}

pub struct Parser {
    session: String,
    scope: String,
    link: Link,
    model: String,
    errors: u64,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn int(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn ev(uuid: Option<String>, ts: Option<i64>, kind: EngineEventKind) -> EngineEvent {
    EngineEvent { uuid, ts, kind }
}

fn notice(uuid: String, text: String) -> EngineEvent {
    ev(Some(uuid), None, EngineEventKind::Notice { text })
}

fn change_kind(change: &Value) -> &str {
    change.get("kind").map(|k| text(k, "type")).unwrap_or("")
}

impl Parser {
    pub fn new(session: String, scope: String, link: Link) -> Self {
        Self { session, scope, link, model: String::new(), errors: 0 }
    }

    fn server_request(&mut self, id: &Value, method: &str) -> Vec<EngineEvent> {
        self.link.requests.lock().unwrap().push((id.clone(), method.to_string()));
        vec![notice(format!("codex:{}:req:{id}", self.scope), format!("Codex asked {method}; Nier runs it in Auto and declined"))]
    }

    fn response(&mut self, id: &Value, v: &Value) -> Vec<EngineEvent> {
        let method = id.as_i64().and_then(|i| self.link.methods.lock().unwrap().remove(&i));
        if let Some(error) = v.get("error") {
            let mut out = vec![notice(format!("codex:{}:rpc:{id}", self.scope), format!("Codex refused {}: {}", method.unwrap_or("a request"), text(error, "message")))];
            if method == Some("turn/start") {
                out.push(ev(None, None, EngineEventKind::TurnEnd));
            }
            return out;
        }
        let result = v.get("result").unwrap_or(&Value::Null);
        if result.get("thread").map(|t| text(t, "id")) == Some(self.session.as_str())
            && let Some(model) = result.get("model").and_then(Value::as_str)
        {
            self.model = model.to_string();
        }
        Vec::new()
    }

    fn notification(&mut self, method: &str, params: &Value) -> Vec<EngineEvent> {
        if params.get("threadId").and_then(Value::as_str).is_some_and(|t| t != self.session) {
            return Vec::new();
        }
        let turn_id = text(params, "turnId");
        match method {
            "turn/started" => {
                *self.link.turn.lock().unwrap() = Some(text(&params["turn"], "id").to_string());
                Vec::new()
            }
            "turn/completed" => self.turn_completed(&params["turn"]),
            "item/started" => self.item(true, turn_id, &params["item"], int(params, "startedAtMs")),
            "item/completed" => self.item(false, turn_id, &params["item"], int(params, "completedAtMs")),
            "thread/compacted" => vec![ev(Some(format!("codex:{}:{turn_id}:compacted", self.session)), None, EngineEventKind::Compacted)],
            "thread/tokenUsage/updated" => self.usage(turn_id, &params["tokenUsage"]),
            "error" if params.get("willRetry").and_then(Value::as_bool) == Some(false) => {
                self.errors += 1;
                vec![notice(format!("codex:{}:{turn_id}:error:{}", self.session, self.errors), format!("Codex error: {}", text(&params["error"], "message")))]
            }
            _ => Vec::new(),
        }
    }

    fn turn_completed(&mut self, turn: &Value) -> Vec<EngineEvent> {
        *self.link.turn.lock().unwrap() = None;
        let base = format!("codex:{}:{}", self.session, text(turn, "id"));
        let ts = turn.get("completedAt").and_then(Value::as_i64).map(|s| s * 1000);
        match text(turn, "status") {
            "completed" => vec![ev(None, ts, EngineEventKind::TurnEnd)],
            "failed" => {
                let message = turn.get("error").map(|e| text(e, "message")).filter(|m| !m.is_empty()).unwrap_or("the turn failed");
                vec![notice(format!("{base}:failed"), format!("Codex: {message}")), ev(None, ts, EngineEventKind::TurnEnd)]
            }
            "interrupted" => vec![ev(Some(format!("{base}:interrupted")), ts, EngineEventKind::UserText { text: INTERRUPTED.into() })],
            _ => Vec::new(),
        }
    }

    fn usage(&mut self, turn_id: &str, usage: &Value) -> Vec<EngineEvent> {
        let last = &usage["last"];
        let cached = int(last, "cachedInputTokens");
        let kind = EngineEventKind::Usage {
            model: self.model.clone(),
            input: (int(last, "inputTokens") - cached).max(0),
            cache_write: int(last, "cacheWriteInputTokens"),
            cache_read: cached,
            output: int(last, "outputTokens"),
            message_id: turn_id.to_string(),
        };
        let mut out = vec![ev(Some(format!("codex:{}:{turn_id}:usage:{}", self.session, int(&usage["total"], "totalTokens"))), None, kind)];
        if let Some(tokens) = usage.get("modelContextWindow").and_then(Value::as_i64) {
            out.push(ev(None, None, EngineEventKind::ContextWindow { tokens }));
        }
        out
    }

    fn item(&mut self, started: bool, turn_id: &str, item: &Value, ts: i64) -> Vec<EngineEvent> {
        let id = text(item, "id");
        let uuid = |suffix: &str| Some(format!("codex:{}:{turn_id}:{id}:{suffix}", self.session));
        let ts = (ts != 0).then_some(ts);
        let call = |name: &str, input: Value| ev(uuid("call"), ts, EngineEventKind::ToolCall { id: id.to_string(), name: name.to_string(), input });
        let result = |content: String, is_error: bool| ev(uuid("result"), ts, EngineEventKind::ToolResult { tool_use_id: id.to_string(), content, is_error });
        match (text(item, "type"), started) {
            ("userMessage", false) => {
                let parts: Vec<&str> = item.get("content").and_then(Value::as_array).into_iter().flatten().filter(|c| text(c, "type") == "text").map(|c| text(c, "text")).collect();
                vec![ev(uuid("user"), ts, EngineEventKind::UserText { text: parts.join("\n") })]
            }
            ("agentMessage", false) => {
                let stop = if text(item, "phase") == "final_answer" { "end_turn" } else { "tool_use" };
                vec![ev(uuid("text"), ts, EngineEventKind::AssistantText { text: text(item, "text").to_string(), message_id: Some(id.to_string()), stop_reason: Some(stop.into()) })]
            }
            ("commandExecution", true) => vec![call("Bash", json!({"command": text(item, "command"), "cwd": text(item, "cwd")}))],
            ("commandExecution", false) => {
                let exit_ok = item.get("exitCode").and_then(Value::as_i64).is_none_or(|c| c == 0);
                vec![result(text(item, "aggregatedOutput").to_string(), text(item, "status") != "completed" || !exit_ok)]
            }
            ("fileChange", true) => {
                let changes: Vec<&Value> = item.get("changes").and_then(Value::as_array).into_iter().flatten().collect();
                let first = changes.first().map(|c| text(c, "path")).unwrap_or("");
                let list: Vec<Value> = changes.iter().map(|c| json!({"path": text(c, "path"), "kind": change_kind(c)})).collect();
                vec![call("Edit", json!({"file_path": first, "changes": list}))]
            }
            ("fileChange", false) => {
                let lines: Vec<String> = item.get("changes").and_then(Value::as_array).into_iter().flatten().map(|c| format!("{} {}", change_kind(c), text(c, "path"))).collect();
                vec![result(lines.join("\n"), text(item, "status") != "completed")]
            }
            ("mcpToolCall", true) => vec![call(&format!("mcp__{}__{}", text(item, "server"), text(item, "tool")), item.get("arguments").cloned().unwrap_or(Value::Null))],
            ("mcpToolCall", false) => {
                let content = match item.get("error").filter(|e| !e.is_null()) {
                    Some(e) => text(e, "message").to_string(),
                    None => {
                        let parts: Vec<&str> = item.get("result").and_then(|r| r.get("content")).and_then(Value::as_array).into_iter().flatten().filter(|c| text(c, "type") == "text").map(|c| text(c, "text")).collect();
                        parts.join("\n")
                    }
                };
                vec![result(content, text(item, "status") == "failed")]
            }
            ("webSearch", false) => vec![call("WebSearch", json!({"query": text(item, "query")})), result(String::new(), false)],
            _ => Vec::new(),
        }
    }
}

impl LineParser for Parser {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return vec![EngineEvent::new(None, EngineEventKind::Unreadable { message: "line is not JSON".into() })];
        };
        match (v.get("method").and_then(Value::as_str), v.get("id")) {
            (Some(method), Some(id)) => self.server_request(id, method),
            (Some(method), None) => self.notification(method, v.get("params").unwrap_or(&Value::Null)),
            (None, Some(id)) => self.response(id, &v),
            (None, None) => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "thr-1";

    fn parser() -> (Parser, Link) {
        let link = Link::default();
        (Parser::new(S.into(), "nier-codex-3".into(), link.clone()), link)
    }

    fn feed(p: &mut Parser, v: Value) -> Vec<EngineEvent> {
        p.parse_line(&format!("{v}\n"))
    }

    fn item_done(turn: &str, item: Value) -> Value {
        json!({"method": "item/completed", "params": {"threadId": S, "turnId": turn, "completedAtMs": 1_700_000_000_500i64, "item": item}})
    }

    fn item_start(turn: &str, item: Value) -> Value {
        json!({"method": "item/started", "params": {"threadId": S, "turnId": turn, "startedAtMs": 1_700_000_000_100i64, "item": item}})
    }

    fn kinds(events: &[EngineEvent]) -> Vec<&EngineEventKind> {
        events.iter().map(|e| &e.kind).collect()
    }

    #[test]
    fn user_message_joins_text_parts() {
        let (mut p, _) = parser();
        let e = feed(&mut p, item_done("t1", json!({"type": "userMessage", "id": "u1", "content": [{"type": "text", "text": "a", "text_elements": []}, {"type": "image", "url": "x"}, {"type": "text", "text": "b", "text_elements": []}]})));
        assert_eq!(kinds(&e), vec![&EngineEventKind::UserText { text: "a\nb".into() }]);
        assert_eq!(e[0].uuid.as_deref(), Some("codex:thr-1:t1:u1:user"));
        assert_eq!(e[0].ts, Some(1_700_000_000_500));
    }

    #[test]
    fn agent_message_final_answer_ends_the_turn_commentary_does_not() {
        let (mut p, _) = parser();
        let fin = feed(&mut p, item_done("t1", json!({"type": "agentMessage", "id": "m1", "text": "done", "phase": "final_answer"})));
        assert_eq!(kinds(&fin), vec![&EngineEventKind::AssistantText { text: "done".into(), message_id: Some("m1".into()), stop_reason: Some("end_turn".into()) }]);
        assert_eq!(fin[0].uuid.as_deref(), Some("codex:thr-1:t1:m1:text"));
        let note = feed(&mut p, item_done("t1", json!({"type": "agentMessage", "id": "m2", "text": "looking", "phase": "commentary"})));
        assert!(matches!(&note[0].kind, EngineEventKind::AssistantText { stop_reason: Some(s), .. } if s == "tool_use"));
        let none = feed(&mut p, item_done("t1", json!({"type": "agentMessage", "id": "m3", "text": "x", "phase": null})));
        assert!(matches!(&none[0].kind, EngineEventKind::AssistantText { stop_reason: Some(s), .. } if s == "tool_use"));
    }

    #[test]
    fn command_call_and_result() {
        let (mut p, _) = parser();
        let call = feed(&mut p, item_start("t1", json!({"type": "commandExecution", "id": "c1", "command": "ls", "cwd": "/w", "status": "inProgress", "commandActions": [], "aggregatedOutput": null, "exitCode": null})));
        assert_eq!(kinds(&call), vec![&EngineEventKind::ToolCall { id: "c1".into(), name: "Bash".into(), input: json!({"command": "ls", "cwd": "/w"}) }]);
        assert_eq!(call[0].uuid.as_deref(), Some("codex:thr-1:t1:c1:call"));
        let ok = feed(&mut p, item_done("t1", json!({"type": "commandExecution", "id": "c1", "command": "ls", "cwd": "/w", "status": "completed", "commandActions": [], "aggregatedOutput": "a\nb\n", "exitCode": 0})));
        assert_eq!(kinds(&ok), vec![&EngineEventKind::ToolResult { tool_use_id: "c1".into(), content: "a\nb\n".into(), is_error: false }]);
        assert_eq!(ok[0].uuid.as_deref(), Some("codex:thr-1:t1:c1:result"));
        let failed = feed(&mut p, item_done("t1", json!({"type": "commandExecution", "id": "c2", "command": "false", "cwd": "/w", "status": "completed", "commandActions": [], "aggregatedOutput": null, "exitCode": 1})));
        assert_eq!(kinds(&failed), vec![&EngineEventKind::ToolResult { tool_use_id: "c2".into(), content: String::new(), is_error: true }]);
        let declined = feed(&mut p, item_done("t1", json!({"type": "commandExecution", "id": "c3", "command": "rm", "cwd": "/w", "status": "declined", "commandActions": [], "aggregatedOutput": null, "exitCode": null})));
        assert!(matches!(&declined[0].kind, EngineEventKind::ToolResult { is_error: true, .. }));
    }

    #[test]
    fn file_change_is_an_edit_call_with_one_line_per_file() {
        let (mut p, _) = parser();
        let changes = json!([{"path": "/w/a.rs", "kind": {"type": "update", "move_path": null}, "diff": "@@"}, {"path": "/w/b.rs", "kind": {"type": "add"}, "diff": "x"}]);
        let call = feed(&mut p, item_start("t1", json!({"type": "fileChange", "id": "f1", "status": "inProgress", "changes": changes})));
        assert_eq!(kinds(&call), vec![&EngineEventKind::ToolCall { id: "f1".into(), name: "Edit".into(), input: json!({"file_path": "/w/a.rs", "changes": [{"path": "/w/a.rs", "kind": "update"}, {"path": "/w/b.rs", "kind": "add"}]}) }]);
        let done = feed(&mut p, item_done("t1", json!({"type": "fileChange", "id": "f1", "status": "completed", "changes": changes})));
        assert_eq!(kinds(&done), vec![&EngineEventKind::ToolResult { tool_use_id: "f1".into(), content: "update /w/a.rs\nadd /w/b.rs".into(), is_error: false }]);
        let bad = feed(&mut p, item_done("t1", json!({"type": "fileChange", "id": "f2", "status": "failed", "changes": changes})));
        assert!(matches!(&bad[0].kind, EngineEventKind::ToolResult { is_error: true, .. }));
    }

    #[test]
    fn mcp_tool_call_and_result_or_error() {
        let (mut p, _) = parser();
        let base = json!({"type": "mcpToolCall", "id": "k1", "server": "nier", "tool": "topic_list", "arguments": {"q": 1}, "status": "inProgress", "result": null, "error": null});
        let call = feed(&mut p, item_start("t1", base.clone()));
        assert_eq!(kinds(&call), vec![&EngineEventKind::ToolCall { id: "k1".into(), name: "mcp__nier__topic_list".into(), input: json!({"q": 1}) }]);
        let mut done = base.clone();
        done["status"] = json!("completed");
        done["result"] = json!({"content": [{"type": "text", "text": "one"}, {"type": "image", "data": "x"}, {"type": "text", "text": "two"}]});
        let ok = feed(&mut p, item_done("t1", done));
        assert_eq!(kinds(&ok), vec![&EngineEventKind::ToolResult { tool_use_id: "k1".into(), content: "one\ntwo".into(), is_error: false }]);
        let mut failed = base;
        failed["status"] = json!("failed");
        failed["error"] = json!({"message": "boom"});
        let bad = feed(&mut p, item_done("t1", failed));
        assert_eq!(kinds(&bad), vec![&EngineEventKind::ToolResult { tool_use_id: "k1".into(), content: "boom".into(), is_error: true }]);
    }

    #[test]
    fn web_search_is_a_call_then_an_empty_result() {
        let (mut p, _) = parser();
        let e = feed(&mut p, item_done("t1", json!({"type": "webSearch", "id": "w1", "query": "rust pipe", "action": null})));
        assert_eq!(kinds(&e), vec![&EngineEventKind::ToolCall { id: "w1".into(), name: "WebSearch".into(), input: json!({"query": "rust pipe"}) }, &EngineEventKind::ToolResult { tool_use_id: "w1".into(), content: String::new(), is_error: false }]);
        assert_ne!(e[0].uuid, e[1].uuid);
    }

    #[test]
    fn other_items_and_unknown_notifications_are_ignored() {
        let (mut p, _) = parser();
        for t in ["reasoning", "plan", "hookPrompt", "dynamicToolCall", "collabAgentToolCall", "subAgentActivity", "imageView", "imageGeneration", "sleep", "functionCallOutput", "enteredReviewMode", "exitedReviewMode", "contextCompaction"] {
            assert!(feed(&mut p, item_done("t1", json!({"type": t, "id": "x"}))).is_empty(), "{t}");
            assert!(feed(&mut p, item_start("t1", json!({"type": t, "id": "x"}))).is_empty(), "{t}");
        }
        assert!(feed(&mut p, json!({"method": "thread/started", "params": {"thread": {"id": S}}})).is_empty());
        assert!(feed(&mut p, json!({"method": "warning", "params": {"message": "m"}})).is_empty());
        assert!(feed(&mut p, json!({"result": {}})).is_empty());
        assert!(p.parse_line("  \n").is_empty());
    }

    #[test]
    fn another_thread_is_ignored() {
        let (mut p, _) = parser();
        let e = feed(&mut p, json!({"method": "item/completed", "params": {"threadId": "child", "turnId": "t9", "completedAtMs": 1, "item": {"type": "agentMessage", "id": "m", "text": "x", "phase": "final_answer"}}}));
        assert!(e.is_empty());
        assert!(feed(&mut p, json!({"method": "turn/started", "params": {"threadId": "child", "turn": {"id": "t9", "items": [], "status": "inProgress"}}})).is_empty());
    }

    #[test]
    fn compaction() {
        let (mut p, _) = parser();
        let e = feed(&mut p, json!({"method": "thread/compacted", "params": {"threadId": S, "turnId": "t1"}}));
        assert_eq!(kinds(&e), vec![&EngineEventKind::Compacted]);
        assert_eq!(e[0].uuid.as_deref(), Some("codex:thr-1:t1:compacted"));
    }

    #[test]
    fn usage_counts_input_without_the_cache_and_reports_the_window() {
        let (mut p, _) = parser();
        feed(&mut p, json!({"id": 2, "result": {"thread": {"id": S}, "model": "gpt-6-astra", "modelProvider": "ccflare"}}));
        let usage = json!({"last": {"inputTokens": 1000, "cachedInputTokens": 800, "cacheWriteInputTokens": 50, "outputTokens": 30, "reasoningOutputTokens": 5, "totalTokens": 1030}, "total": {"inputTokens": 5000, "cachedInputTokens": 4000, "outputTokens": 90, "reasoningOutputTokens": 9, "totalTokens": 5090}, "modelContextWindow": 272000});
        let e = feed(&mut p, json!({"method": "thread/tokenUsage/updated", "params": {"threadId": S, "turnId": "t1", "tokenUsage": usage}}));
        assert_eq!(kinds(&e), vec![&EngineEventKind::Usage { model: "gpt-6-astra".into(), input: 200, cache_write: 50, cache_read: 800, output: 30, message_id: "t1".into() }, &EngineEventKind::ContextWindow { tokens: 272000 }]);
        assert_eq!(e[0].uuid.as_deref(), Some("codex:thr-1:t1:usage:5090"));
        assert_eq!(e[1].uuid, None);
        let mut bare = usage;
        bare["modelContextWindow"] = Value::Null;
        bare["last"].as_object_mut().unwrap().remove("cacheWriteInputTokens");
        let e = feed(&mut p, json!({"method": "thread/tokenUsage/updated", "params": {"threadId": S, "turnId": "t1", "tokenUsage": bare}}));
        assert_eq!(e.len(), 1);
        assert!(matches!(&e[0].kind, EngineEventKind::Usage { cache_write: 0, .. }));
    }

    #[test]
    fn turn_lifecycle_tracks_the_current_turn_and_ends_it_once() {
        let (mut p, link) = parser();
        assert!(feed(&mut p, json!({"method": "turn/started", "params": {"threadId": S, "turn": {"id": "t1", "items": [], "status": "inProgress"}}})).is_empty());
        assert_eq!(link.turn.lock().unwrap().as_deref(), Some("t1"));
        let done = feed(&mut p, json!({"method": "turn/completed", "params": {"threadId": S, "turn": {"id": "t1", "items": [], "status": "completed", "completedAt": 1_700_000_001i64}}}));
        assert_eq!(kinds(&done), vec![&EngineEventKind::TurnEnd]);
        assert_eq!(done[0].ts, Some(1_700_000_001_000));
        assert_eq!(*link.turn.lock().unwrap(), None);
    }

    #[test]
    fn a_failed_turn_gives_a_notice_then_one_turn_end() {
        let (mut p, link) = parser();
        feed(&mut p, json!({"method": "turn/started", "params": {"threadId": S, "turn": {"id": "t2", "items": [], "status": "inProgress"}}}));
        let e = feed(&mut p, json!({"method": "turn/completed", "params": {"threadId": S, "turn": {"id": "t2", "items": [], "status": "failed", "error": {"message": "usage limit", "codexErrorInfo": "usageLimitExceeded"}}}}));
        assert_eq!(kinds(&e), vec![&EngineEventKind::Notice { text: "Codex: usage limit".into() }, &EngineEventKind::TurnEnd]);
        assert_eq!(e[0].uuid.as_deref(), Some("codex:thr-1:t2:failed"));
        assert_eq!(*link.turn.lock().unwrap(), None);
    }

    #[test]
    fn an_interrupted_turn_is_only_the_interrupt_notice_text() {
        let (mut p, _) = parser();
        let e = feed(&mut p, json!({"method": "turn/completed", "params": {"threadId": S, "turn": {"id": "t3", "items": [], "status": "interrupted"}}}));
        assert_eq!(kinds(&e), vec![&EngineEventKind::UserText { text: "[Request interrupted by user]".into() }]);
        assert_eq!(e[0].uuid.as_deref(), Some("codex:thr-1:t3:interrupted"));
    }

    #[test]
    fn error_notification_only_when_it_will_not_retry() {
        let (mut p, _) = parser();
        let retry = feed(&mut p, json!({"method": "error", "params": {"threadId": S, "turnId": "t1", "willRetry": true, "error": {"message": "flaky"}}}));
        assert!(retry.is_empty());
        let fatal = feed(&mut p, json!({"method": "error", "params": {"threadId": S, "turnId": "t1", "willRetry": false, "error": {"message": "stream closed"}}}));
        assert_eq!(kinds(&fatal), vec![&EngineEventKind::Notice { text: "Codex error: stream closed".into() }]);
    }

    #[test]
    fn a_json_rpc_error_on_turn_start_is_a_notice_and_a_turn_end() {
        let (mut p, link) = parser();
        link.methods.lock().unwrap().insert(5, "turn/start");
        link.methods.lock().unwrap().insert(6, "turn/steer");
        let e = feed(&mut p, json!({"id": 5, "error": {"code": -32600, "message": "bad model"}}));
        assert_eq!(kinds(&e), vec![&EngineEventKind::Notice { text: "Codex refused turn/start: bad model".into() }, &EngineEventKind::TurnEnd]);
        let steer = feed(&mut p, json!({"id": 6, "error": {"code": -32600, "message": "no active turn"}}));
        assert_eq!(kinds(&steer), vec![&EngineEventKind::Notice { text: "Codex refused turn/steer: no active turn".into() }]);
        assert!(link.methods.lock().unwrap().is_empty());
        let unknown = feed(&mut p, json!({"id": 9, "error": {"code": 1, "message": "m"}}));
        assert_eq!(kinds(&unknown), vec![&EngineEventKind::Notice { text: "Codex refused a request: m".into() }]);
    }

    #[test]
    fn a_server_request_is_queued_and_announced() {
        let (mut p, link) = parser();
        let e = feed(&mut p, json!({"id": 0, "method": "item/commandExecution/requestApproval", "params": {"threadId": S, "turnId": "t1", "itemId": "c1"}}));
        assert_eq!(kinds(&e), vec![&EngineEventKind::Notice { text: "Codex asked item/commandExecution/requestApproval; Nier runs it in Auto and declined".into() }]);
        assert_eq!(*link.requests.lock().unwrap(), vec![(json!(0), "item/commandExecution/requestApproval".to_string())]);
        feed(&mut p, json!({"id": "abc", "method": "mcpServer/elicitation/request", "params": {}}));
        assert_eq!(link.requests.lock().unwrap()[1].0, json!("abc"));
    }

    #[test]
    fn a_line_that_is_not_json_is_unreadable() {
        let (mut p, _) = parser();
        let e = p.parse_line("not json\n");
        assert!(matches!(&e[0].kind, EngineEventKind::Unreadable { .. }));
    }

    #[test]
    fn two_reads_of_the_same_file_give_the_same_uuids_and_two_turns_differ() {
        let lines = [
            item_done("t1", json!({"type": "agentMessage", "id": "item-1", "text": "a", "phase": "final_answer"})),
            item_done("t2", json!({"type": "agentMessage", "id": "item-1", "text": "b", "phase": "final_answer"})),
            json!({"method": "turn/completed", "params": {"threadId": S, "turn": {"id": "t2", "items": [], "status": "failed", "error": {"message": "x"}}}}),
        ];
        let read = || {
            let (mut p, _) = parser();
            lines.iter().flat_map(|l| feed(&mut p, l.clone())).map(|e| e.uuid).collect::<Vec<_>>()
        };
        let (first, second) = (read(), read());
        assert_eq!(first, second);
        assert_eq!(first[0].as_deref(), Some("codex:thr-1:t1:item-1:text"));
        assert_eq!(first[1].as_deref(), Some("codex:thr-1:t2:item-1:text"));
        assert_ne!(first[0], first[1]);
    }
}
