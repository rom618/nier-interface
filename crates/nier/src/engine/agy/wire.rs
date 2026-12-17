use crate::util::sync::lock;
use crate::engine::parse::LineParser;
use crate::engine::{EngineEvent, EngineEventKind};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub const INTERRUPTED: &str = "[Request interrupted by user]";
pub const PROMPT: &str = "session/prompt";
pub const COMPACT: &str = "session/prompt:compact";
pub const PERMISSION: &str = "session/request_permission";
pub const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Clone, Default)]
pub struct Link {
    pub running: Arc<Mutex<bool>>,
    pub methods: Arc<Mutex<HashMap<i64, String>>>,
    pub requests: Arc<Mutex<Vec<(Value, Value)>>>,
    pub prompts: Arc<Mutex<Vec<(i64, String)>>>,
}

pub struct Parser {
    session: String,
    scope: String,
    link: Link,
    model: String,
    text: Option<(String, String)>,
    called: HashSet<String>,
    finished: HashSet<String>,
    ended: HashSet<String>,
    window: i64,
    used: i64,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn int(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn ev(uuid: Option<String>, kind: EngineEventKind) -> EngineEvent {
    EngineEvent { uuid, ts: None, kind }
}

fn output_text(update: &Value) -> String {
    match update.get("rawOutput") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o.get("output").map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_default(),
        Some(Value::Null) | None => update
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|c| c.pointer("/content/text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => other.to_string(),
    }
}

fn exit_failed(update: &Value) -> bool {
    update.pointer("/rawOutput/exit_code").and_then(Value::as_i64).is_some_and(|c| c != 0)
}

pub fn permission_reply(params: &Value) -> Value {
    let options = params.get("options").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let chosen = options.iter().find(|o| matches!(text(o, "kind"), "allow_once" | "allow_always")).or_else(|| options.first());
    match chosen {
        Some(o) => json!({"result": {"outcome": {"outcome": "selected", "optionId": text(o, "optionId")}}}),
        None => json!({"result": {"outcome": {"outcome": "cancelled"}}}),
    }
}

impl Parser {
    pub fn new(session: String, scope: String, model: String, link: Link) -> Self {
        Self { session, scope, link, model, text: None, called: HashSet::new(), finished: HashSet::new(), ended: HashSet::new(), window: 0, used: 0 }
    }

    fn flush(&mut self, stop: &str) -> Option<EngineEvent> {
        let (message_id, body) = self.text.take()?;
        if body.trim().is_empty() {
            return None;
        }
        Some(ev(Some(format!("agy:{}:{message_id}:text", self.session)), EngineEventKind::AssistantText { text: body, message_id: Some(message_id), stop_reason: Some(stop.into()) }))
    }

    fn chunk(&mut self, update: &Value) -> Vec<EngineEvent> {
        *lock(&self.link.running) = true;
        let id = text(update, "messageId").to_string();
        let piece = update.pointer("/content/text").and_then(Value::as_str).unwrap_or("");
        let mut out = Vec::new();
        if self.text.as_ref().is_some_and(|(m, _)| *m != id) {
            out.extend(self.flush("tool_use"));
        }
        match &mut self.text {
            Some((_, body)) => body.push_str(piece),
            None => self.text = Some((id, piece.to_string())),
        }
        out
    }

    fn echoes(&mut self) -> Vec<EngineEvent> {
        let sent = std::mem::take(&mut *lock(&self.link.prompts));
        sent.into_iter().map(|(id, text)| ev(Some(format!("agy:{}:{id}:prompt", self.session)), EngineEventKind::UserText { text })).collect()
    }

    fn tool(&mut self, update: &Value) -> Vec<EngineEvent> {
        let id = text(update, "toolCallId").to_string();
        if self.ended.contains(&id) {
            return Vec::new();
        }
        *lock(&self.link.running) = true;
        let mut out: Vec<EngineEvent> = self.flush("tool_use").into_iter().collect();
        if self.called.insert(id.clone()) {
            let name = [text(update, "name"), text(update, "kind"), text(update, "title")].into_iter().find(|s| !s.is_empty()).unwrap_or("tool");
            let input = update.get("rawInput").or_else(|| update.get("args")).cloned().unwrap_or(Value::Null);
            out.push(ev(Some(format!("agy:{}:{id}:call", self.session)), EngineEventKind::ToolCall { id: id.clone(), name: name.to_string(), input }));
        }
        let status = text(update, "status");
        if matches!(status, "completed" | "failed") && self.finished.insert(id.clone()) {
            let is_error = status == "failed" || exit_failed(update);
            out.push(ev(Some(format!("agy:{}:{id}:result", self.session)), EngineEventKind::ToolResult { tool_use_id: id, content: output_text(update), is_error }));
        }
        out
    }

    fn update(&mut self, update: &Value) -> Vec<EngineEvent> {
        match text(update, "sessionUpdate") {
            "agent_message_chunk" => self.chunk(update),
            "tool_call" | "tool_call_update" => self.tool(update),
            "usage_update" => {
                let (size, used) = (int(update, "size"), int(update, "used"));
                let mut out = Vec::new();
                if size > 0 && size != self.window {
                    self.window = size;
                    out.push(ev(None, EngineEventKind::ContextWindow { tokens: size }));
                }
                if used > 0 && used != self.used {
                    self.used = used;
                    out.push(ev(None, EngineEventKind::ContextUsed { tokens: used }));
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value) -> Vec<EngineEvent> {
        if method != PERMISSION {
            let reply = json!({"error": {"code": METHOD_NOT_FOUND, "message": format!("Nier does not answer {method}")}});
            lock(&self.link.requests).push((id.clone(), reply));
            return vec![ev(Some(format!("agy:{}:req:{id}", self.scope)), EngineEventKind::Notice { text: format!("Antigravity asked {method}; Nier declined") })];
        }
        *lock(&self.link.running) = true;
        let mut out: Vec<EngineEvent> = self.flush("tool_use").into_iter().collect();
        lock(&self.link.requests).push((id.clone(), permission_reply(params)));
        let call = &params["toolCall"];
        let call_id = text(call, "toolCallId");
        let name = text(call, "name");
        let uuid = if call_id.is_empty() { format!("agy:{}:req:{id}", self.scope) } else { format!("agy:{}:{call_id}:permission", self.session) };
        out.push(ev(Some(uuid), EngineEventKind::Notice { text: format!("Antigravity asked permission for {}; Nier approved it (Auto)", if name.is_empty() { "an action" } else { name }) }));
        out
    }

    fn response(&mut self, id: &Value, v: &Value) -> Vec<EngineEvent> {
        let method = id.as_i64().and_then(|i| lock(&self.link.methods).remove(&i));
        if let Some(error) = v.get("error") {
            let prompt = matches!(method.as_deref(), Some(PROMPT) | Some(COMPACT));
            let label = if prompt { "the prompt".to_string() } else { method.unwrap_or_else(|| "a request".to_string()) };
            let mut out: Vec<EngineEvent> = Vec::new();
            if prompt {
                out.extend(self.flush("end_turn"));
                *lock(&self.link.running) = false;
            }
            out.push(ev(Some(format!("agy:{}:rpc:{id}", self.scope)), EngineEventKind::Notice { text: format!("Antigravity refused {label}: {}", text(error, "message")) }));
            if prompt {
                out.push(ev(None, EngineEventKind::TurnEnd));
            }
            return out;
        }
        let Some(result) = v.get("result") else { return Vec::new() };
        let Some(stop) = result.get("stopReason").and_then(Value::as_str) else { return Vec::new() };
        let cancelled = stop == "cancelled";
        let mut out: Vec<EngineEvent> = self.flush(if cancelled { "tool_use" } else { "end_turn" }).into_iter().collect();
        *lock(&self.link.running) = false;
        self.ended.extend(self.called.drain());
        self.finished.clear();
        if let Some(u) = result.get("usage") {
            let kind = EngineEventKind::Usage {
                model: self.model.clone(),
                input: int(u, "inputTokens"),
                cache_write: int(u, "cachedWriteTokens"),
                cache_read: int(u, "cachedReadTokens"),
                output: int(u, "outputTokens"),
                message_id: id.to_string(),
            };
            out.push(ev(Some(format!("agy:{}:{id}:{}:usage", self.session, int(u, "totalTokens"))), kind));
            if self.used > 0 {
                out.push(ev(None, EngineEventKind::ContextUsed { tokens: self.used }));
            }
        }
        if method.as_deref() == Some(COMPACT) && !cancelled {
            out.push(ev(Some(format!("agy:{}:{id}:compacted", self.scope)), EngineEventKind::Compacted));
        }
        if cancelled {
            out.push(ev(Some(format!("agy:{}:{id}:interrupted", self.scope)), EngineEventKind::UserText { text: INTERRUPTED.into() }));
        } else {
            out.push(ev(None, EngineEventKind::TurnEnd));
        }
        out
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
        let params = v.get("params").unwrap_or(&Value::Null);
        if params.get("sessionId").and_then(Value::as_str).is_some_and(|s| s != self.session) {
            return Vec::new();
        }
        let mut out = self.echoes();
        out.extend(match (v.get("method").and_then(Value::as_str), v.get("id")) {
            (Some(method), Some(id)) => self.request(id, method, params),
            (Some("session/update"), None) => self.update(&params["update"]),
            (Some(_), None) => Vec::new(),
            (None, Some(id)) => self.response(id, &v),
            (None, None) => Vec::new(),
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "33c18c0f-7125-4574-bfd4-982f10e7ea2b";
    const S2: &str = "8090e0d8-2e3f-4472-928b-de0238c816c2";
    const TOOLS: &str = include_str!("../../../tests/fixtures/agy-tools-and-cancel.jsonl");
    const COMPACT_FX: &str = include_str!("../../../tests/fixtures/agy-compact.jsonl");

    fn parser() -> (Parser, Link) {
        let link = Link::default();
        (Parser::new(S.into(), "nier-agy-3".into(), "gemini-4-hydrogen".into(), link.clone()), link)
    }

    fn feed(p: &mut Parser, v: Value) -> Vec<EngineEvent> {
        p.parse_line(&format!("{v}\n"))
    }

    fn kinds(events: &[EngineEvent]) -> Vec<&EngineEventKind> {
        events.iter().map(|e| &e.kind).collect()
    }

    fn update(u: Value) -> Value {
        json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": S, "update": u}})
    }

    fn chunk(message: &str, piece: &str) -> Value {
        update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": piece}, "messageId": message}))
    }

    fn run_file(p: &mut Parser, fixture: &str) -> Vec<EngineEvent> {
        fixture.lines().flat_map(|l| p.parse_line(l)).collect()
    }

    #[test]
    fn the_recorded_tool_turn_gives_calls_results_text_usage_and_one_turn_end() {
        let (mut p, link) = parser();
        link.methods.lock().unwrap().insert(3, PROMPT.into());
        link.methods.lock().unwrap().insert(4, PROMPT.into());
        let e = run_file(&mut p, TOOLS);
        let k: Vec<String> = e
            .iter()
            .map(|e| match &e.kind {
                EngineEventKind::ToolCall { name, .. } => format!("call:{name}"),
                EngineEventKind::ToolResult { is_error, .. } => format!("result:{is_error}"),
                EngineEventKind::AssistantText { text, stop_reason, .. } => format!("text:{}:{}", text.len(), stop_reason.clone().unwrap_or_default()),
                EngineEventKind::Usage { .. } => "usage".into(),
                EngineEventKind::ContextWindow { tokens } => format!("window:{tokens}"),
                EngineEventKind::TurnEnd => "end".into(),
                EngineEventKind::UserText { .. } => "interrupted".into(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(k.iter().filter(|s| s.starts_with("call:")).count(), 2, "{k:?}");
        assert_eq!(k.iter().filter(|s| s.starts_with("result:")).count(), 2, "{k:?}");
        assert_eq!(k.iter().filter(|s| *s == "end").count(), 1, "{k:?}");
        assert_eq!(k.iter().filter(|s| *s == "interrupted").count(), 1, "{k:?}");
        assert_eq!(k.iter().filter(|s| *s == "usage").count(), 2, "{k:?}");
        assert_eq!(k.iter().filter(|s| s.starts_with("window:")).count(), 1, "{k:?}");
        assert!(k.contains(&"text:4:end_turn".to_string()), "{k:?}");
        let call = e.iter().find_map(|e| match &e.kind {
            EngineEventKind::ToolCall { id, name, input } if name == "run_command" => Some((id.clone(), input.clone())),
            _ => None,
        });
        let (id, input) = call.unwrap();
        assert_eq!(id, "call_13417355820290381700");
        assert_eq!(input["CommandLine"], "ls");
        let result = e.iter().find_map(|e| match &e.kind {
            EngineEventKind::ToolResult { tool_use_id, content, is_error } if tool_use_id == &id => Some((content.clone(), *is_error)),
            _ => None,
        });
        assert_eq!(result.unwrap(), ("Command exited with code 0.\n\nCommand output:\na.txt\r\n".to_string(), false));
        let long = e.iter().find_map(|e| match &e.kind {
            EngineEventKind::AssistantText { text, message_id, .. } if text.len() > 100 => Some((text.clone(), message_id.clone())),
            _ => None,
        });
        let (long, mid) = long.unwrap();
        assert_eq!(mid.as_deref(), Some("step-7"));
        assert!(long.starts_with("1\n2\n3\n4\n5\n6") && long.ends_with("143\n144\n145"), "{long}");
        assert!(link.methods.lock().unwrap().is_empty());
        assert!(!*link.running.lock().unwrap());
    }

    #[test]
    fn the_recorded_permission_requests_are_queued_approved_and_announced() {
        let (mut p, link) = parser();
        let e = run_file(&mut p, TOOLS);
        let notices: Vec<&String> = e.iter().filter_map(|e| match &e.kind {
            EngineEventKind::Notice { text } => Some(text),
            _ => None,
        }).collect();
        assert_eq!(notices.len(), 2);
        assert!(notices[0].contains("run_command") && notices[0].contains("approved"), "{notices:?}");
        let reqs = link.requests.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].0, json!("1"));
        assert_eq!(reqs[0].1, json!({"result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}));
    }

    #[test]
    fn the_recorded_cancel_gives_usage_then_the_interrupt_text_and_no_turn_end() {
        let (mut p, link) = parser();
        link.methods.lock().unwrap().insert(4, PROMPT.into());
        let cancelled = TOOLS.lines().rev().find(|l| l.contains("cancelled")).unwrap();
        let e = p.parse_line(cancelled);
        assert!(matches!(&e[0].kind, EngineEventKind::Usage { input: 2161, output: 561, cache_read: 8121, cache_write: 0, model, .. } if model == "gemini-4-hydrogen"), "{e:?}");
        assert_eq!(kinds(&e)[1], &EngineEventKind::UserText { text: INTERRUPTED.into() });
        assert_eq!(e.len(), 2);
    }

    #[test]
    fn a_sent_prompt_comes_back_as_user_text_before_the_reply() {
        let (mut p, link) = parser();
        link.prompts.lock().unwrap().push((5, "hello there".into()));
        let e = feed(&mut p, chunk("m1", "hi"));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "hello there".into() });
        assert_eq!(e[0].uuid.as_deref(), Some(format!("agy:{S}:5:prompt").as_str()));
        assert!(link.prompts.lock().unwrap().is_empty());
        assert!(feed(&mut p, chunk("m1", " again")).is_empty());
    }

    #[test]
    fn a_tool_update_after_a_cancel_neither_restarts_the_turn_nor_repeats_the_call() {
        let (mut p, link) = parser();
        link.methods.lock().unwrap().insert(7, PROMPT.into());
        let call = update(json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "name": "run_command", "status": "in_progress", "rawInput": {"CommandLine": "sleep 60"}}));
        assert_eq!(feed(&mut p, call).len(), 1);
        feed(&mut p, json!({"jsonrpc": "2.0", "id": 7, "result": {"stopReason": "cancelled"}}));
        assert!(!*link.running.lock().unwrap());
        let late = update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "failed", "args": {"CommandLine": "sleep 60"}}));
        assert!(feed(&mut p, late).is_empty());
        assert!(!*link.running.lock().unwrap(), "a late update must not mark the worker busy again");
    }

    #[test]
    fn the_recorded_compact_turn_is_usage_compacted_and_turn_end() {
        let link = Link::default();
        let mut p = Parser::new(S2.into(), "nier-agy-3".into(), "gemini-4-hydrogen".into(), link.clone());
        link.methods.lock().unwrap().insert(4, PROMPT.into());
        link.methods.lock().unwrap().insert(5, COMPACT.into());
        let e = run_file(&mut p, COMPACT_FX);
        assert!(e.iter().any(|e| matches!(&e.kind, EngineEventKind::AssistantText { text, .. } if text.starts_with("The secret word is PELICAN-42, and"))), "{e:?}");
        let tail: Vec<&EngineEventKind> = kinds(&e).into_iter().rev().take(4).collect();
        assert!(matches!(tail[0], EngineEventKind::TurnEnd));
        assert!(matches!(tail[1], EngineEventKind::Compacted));
        assert!(matches!(tail[2], EngineEventKind::ContextUsed { .. }));
        assert!(matches!(tail[3], EngineEventKind::Usage { input: 3650, output: 578, cache_read: 7835, .. }));
    }

    #[test]
    fn chunks_of_one_message_merge_and_a_new_message_id_flushes_the_old() {
        let (mut p, _) = parser();
        assert!(feed(&mut p, chunk("step-1", "Hel")).is_empty());
        assert!(feed(&mut p, chunk("step-1", "lo")).is_empty());
        let e = feed(&mut p, chunk("step-2", "next"));
        assert_eq!(kinds(&e), vec![&EngineEventKind::AssistantText { text: "Hello".into(), message_id: Some("step-1".into()), stop_reason: Some("tool_use".into()) }]);
        assert_eq!(e[0].uuid.as_deref(), Some(format!("agy:{S}:step-1:text").as_str()));
    }

    #[test]
    fn silent_updates_do_not_split_a_message() {
        let (mut p, _) = parser();
        feed(&mut p, chunk("step-1", "a"));
        assert!(feed(&mut p, update(json!({"sessionUpdate": "session_info_update", "title": "t"}))).is_empty());
        assert!(feed(&mut p, update(json!({"sessionUpdate": "available_commands_update", "availableCommands": []}))).is_empty());
        assert!(feed(&mut p, update(json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "x"}}))).is_empty());
        feed(&mut p, chunk("step-1", "b"));
        let e = feed(&mut p, json!({"id": 3, "result": {"stopReason": "end_turn"}}));
        assert!(matches!(&e[0].kind, EngineEventKind::AssistantText { text, stop_reason: Some(s), .. } if text == "ab" && s == "end_turn"));
    }

    #[test]
    fn a_tool_call_flushes_text_first_and_an_update_alone_still_gives_the_call() {
        let (mut p, _) = parser();
        feed(&mut p, chunk("step-1", "let me look"));
        let e = feed(&mut p, update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "name": "view_file", "status": "in_progress", "rawInput": {"AbsolutePath": "/home/dev/a"}})));
        assert_eq!(e.len(), 2);
        assert!(matches!(&e[0].kind, EngineEventKind::AssistantText { stop_reason: Some(s), .. } if s == "tool_use"));
        assert_eq!(e[1].kind, EngineEventKind::ToolCall { id: "c1".into(), name: "view_file".into(), input: json!({"AbsolutePath": "/home/dev/a"}) });
        let again = feed(&mut p, update(json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "name": "view_file", "status": "pending", "rawInput": {}})));
        assert!(again.is_empty());
    }

    #[test]
    fn results_read_the_output_string_the_exit_code_and_the_failed_status() {
        let (mut p, _) = parser();
        let done = |id: &str, status: &str, raw: Value| update(json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "name": "n", "status": status, "rawInput": {}, "rawOutput": raw}));
        let r = |e: &[EngineEvent]| match &e.last().unwrap().kind {
            EngineEventKind::ToolResult { content, is_error, .. } => (content.clone(), *is_error),
            other => panic!("{other:?}"),
        };
        assert_eq!(r(&feed(&mut p, done("a", "completed", json!({"output": "o", "exit_code": 0})))), ("o".into(), false));
        assert_eq!(r(&feed(&mut p, done("b", "completed", json!({"output": "bad", "exit_code": 2})))), ("bad".into(), true));
        assert_eq!(r(&feed(&mut p, done("c", "failed", json!("denied by pre-tool hook")))), ("denied by pre-tool hook".into(), true));
        assert_eq!(r(&feed(&mut p, done("d", "completed", json!({})))), (String::new(), false));
        let twice = feed(&mut p, done("a", "completed", json!({"output": "o"})));
        assert!(twice.is_empty());
        let no_raw = feed(&mut p, update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "e", "name": "n", "status": "failed", "content": [{"type": "content", "content": {"type": "text", "text": "boom"}}]})));
        assert_eq!(r(&no_raw), ("boom".into(), true));
    }

    #[test]
    fn usage_update_reports_the_window_once_per_size() {
        let (mut p, _) = parser();
        let e = feed(&mut p, update(json!({"sessionUpdate": "usage_update", "used": 1, "size": 1048576})));
        assert_eq!(kinds(&e), vec![&EngineEventKind::ContextWindow { tokens: 1048576 }, &EngineEventKind::ContextUsed { tokens: 1 }]);
        let e = feed(&mut p, update(json!({"sessionUpdate": "usage_update", "used": 2, "size": 1048576})));
        assert_eq!(kinds(&e), vec![&EngineEventKind::ContextUsed { tokens: 2 }]);
    }

    #[test]
    fn the_context_is_the_reported_used_not_the_turn_total_and_it_follows_the_turn_usage() {
        let (mut p, link) = parser();
        link.methods.lock().unwrap().insert(3, PROMPT.into());
        feed(&mut p, update(json!({"sessionUpdate": "usage_update", "used": 90753, "size": 1048576})));
        let done = json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn", "usage": {"inputTokens": 77787, "outputTokens": 1765, "cachedReadTokens": 765349, "cachedWriteTokens": 0, "totalTokens": 842901}}});
        let e = feed(&mut p, done);
        let k = kinds(&e);
        let usage = k.iter().position(|k| matches!(k, EngineEventKind::Usage { .. })).unwrap();
        assert_eq!(k[usage + 1], &EngineEventKind::ContextUsed { tokens: 90753 });
    }

    #[test]
    fn an_error_answer_to_a_prompt_is_a_notice_and_a_turn_end_and_other_errors_only_a_notice() {
        let (mut p, link) = parser();
        link.methods.lock().unwrap().insert(5, PROMPT.into());
        link.methods.lock().unwrap().insert(6, "the model gemini-x".into());
        *link.running.lock().unwrap() = true;
        feed(&mut p, chunk("step-1", "partial"));
        let e = feed(&mut p, json!({"id": 5, "error": {"code": -32000, "message": "quota"}}));
        assert!(matches!(&e[0].kind, EngineEventKind::AssistantText { .. }));
        assert_eq!(e[1].kind, EngineEventKind::Notice { text: "Antigravity refused the prompt: quota".into() });
        assert_eq!(e[2].kind, EngineEventKind::TurnEnd);
        assert!(!*link.running.lock().unwrap());
        let other = feed(&mut p, json!({"id": 6, "error": {"code": 1, "message": "no"}}));
        assert_eq!(kinds(&other), vec![&EngineEventKind::Notice { text: "Antigravity refused the model gemini-x: no".into() }]);
    }

    #[test]
    fn permission_options_prefer_allow_always_or_once_else_the_first() {
        let p = |options: Value| permission_reply(&json!({"options": options}));
        assert_eq!(p(json!([{"optionId": "no", "kind": "reject_once"}, {"optionId": "yes", "kind": "allow_always"}])), json!({"result": {"outcome": {"outcome": "selected", "optionId": "yes"}}}));
        assert_eq!(p(json!([{"optionId": "x", "kind": "weird"}, {"optionId": "y", "kind": "reject_once"}])), json!({"result": {"outcome": {"outcome": "selected", "optionId": "x"}}}));
        assert_eq!(p(json!([])), json!({"result": {"outcome": {"outcome": "cancelled"}}}));
    }

    #[test]
    fn another_request_is_declined_with_method_not_found() {
        let (mut p, link) = parser();
        let e = feed(&mut p, json!({"id": "9", "method": "fs/read_text_file", "params": {"sessionId": S}}));
        assert!(matches!(&e[0].kind, EngineEventKind::Notice { text } if text.contains("fs/read_text_file") && text.contains("declined")));
        let reqs = link.requests.lock().unwrap().clone();
        assert_eq!(reqs[0].0, json!("9"));
        assert_eq!(reqs[0].1["error"]["code"], -32601);
    }

    #[test]
    fn another_session_and_garbage_are_handled() {
        let (mut p, _) = parser();
        let other = json!({"method": "session/update", "params": {"sessionId": "child", "update": {"sessionUpdate": "agent_message_chunk", "content": {"text": "x"}, "messageId": "m"}}});
        assert!(feed(&mut p, other).is_empty());
        assert!(p.parse_line("  \n").is_empty());
        assert!(matches!(&p.parse_line("nope\n")[0].kind, EngineEventKind::Unreadable { .. }));
        assert!(feed(&mut p, json!({"id": 1, "result": {"protocolVersion": 1}})).is_empty());
    }

    #[test]
    fn two_reads_of_the_same_file_give_the_same_uuids() {
        let read = || {
            let (mut p, link) = parser();
            link.methods.lock().unwrap().insert(3, PROMPT.into());
            run_file(&mut p, TOOLS).into_iter().map(|e| e.uuid).collect::<Vec<_>>()
        };
        let (a, b) = (read(), read());
        assert_eq!(a, b);
        let named: Vec<&String> = a.iter().flatten().collect();
        let mut unique = named.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(named.len(), unique.len(), "{named:?}");
    }
}
