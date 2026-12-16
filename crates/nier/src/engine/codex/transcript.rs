use crate::engine::claude_code::transcript::parse_timestamp_ms;
use crate::engine::parse::LineParser;
use crate::engine::{EngineEvent, EngineEventKind};
use serde_json::Value;

const NOISE: &[&str] = &["event_msg", "turn_context", "compacted"];
const CONTEXT_PREFIXES: &[&str] = &["<environment_context>", "<user_instructions>", "<INSTRUCTIONS>", "# AGENTS.md instructions"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionMeta {
    pub id: String,
    pub cwd: Option<String>,
    pub timestamp: Option<i64>,
}

pub fn session_meta(line: &str) -> Option<SessionMeta> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if v.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    let p = v.get("payload")?;
    let id = p.get("id").and_then(Value::as_str)?.to_string();
    let cwd = p.get("cwd").and_then(Value::as_str).map(str::to_string);
    let timestamp = p.get("timestamp").and_then(Value::as_str).or_else(|| v.get("timestamp").and_then(Value::as_str)).and_then(parse_timestamp_ms);
    Some(SessionMeta { id, cwd, timestamp })
}

fn message_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| matches!(b.get("type").and_then(Value::as_str), Some("input_text" | "output_text" | "text")))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn output_text(v: &Value) -> String {
    match v {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Object(o)) => o.get("output").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| s.clone()),
            _ => s.clone(),
        },
        Value::Object(o) => o.get("output").or_else(|| o.get("content")).map(output_text).unwrap_or_default(),
        Value::Array(_) => message_text(v),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[derive(Default)]
pub struct CodexParser;

impl CodexParser {
    pub fn new() -> Self {
        Self
    }
}

impl LineParser for CodexParser {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return vec![EngineEvent::new(None, EngineEventKind::Unreadable { message: "line is not JSON".into() })];
        };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "session_meta" || NOISE.contains(&kind) {
            return Vec::new();
        }
        if kind != "response_item" {
            return vec![EngineEvent::new(None, EngineEventKind::Unknown { kind: kind.to_string() })];
        }
        let ts = v.get("timestamp").and_then(Value::as_str).and_then(parse_timestamp_ms);
        let p = v.get("payload").unwrap_or(&Value::Null);
        let mut out = match p.get("type").and_then(Value::as_str).unwrap_or("") {
            "message" => {
                let text = message_text(p.get("content").unwrap_or(&Value::Null));
                let text = text.trim();
                if text.is_empty() {
                    Vec::new()
                } else {
                    match p.get("role").and_then(Value::as_str) {
                        Some("user") if CONTEXT_PREFIXES.iter().any(|c| text.starts_with(c)) => Vec::new(),
                        Some("user") => vec![EngineEvent::new(None, EngineEventKind::UserText { text: text.to_string() })],
                        Some("assistant") => vec![EngineEvent::new(None, EngineEventKind::AssistantText { text: text.to_string(), message_id: p.get("id").and_then(Value::as_str).map(str::to_string), stop_reason: None })],
                        _ => Vec::new(),
                    }
                }
            }
            "function_call" | "custom_tool_call" | "local_shell_call" => {
                let id = p.get("call_id").or_else(|| p.get("id")).and_then(Value::as_str).unwrap_or("").to_string();
                let raw = p.get("arguments").or_else(|| p.get("input")).or_else(|| p.get("action")).cloned().unwrap_or(Value::Null);
                let input = match &raw {
                    Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| raw.clone()),
                    _ => raw,
                };
                let name = p.get("name").and_then(Value::as_str).unwrap_or("shell").to_string();
                vec![EngineEvent::new(None, EngineEventKind::ToolCall { id, name, input })]
            }
            "function_call_output" | "custom_tool_call_output" => {
                let id = p.get("call_id").and_then(Value::as_str).unwrap_or("").to_string();
                vec![EngineEvent::new(None, EngineEventKind::ToolResult { tool_use_id: id, content: output_text(p.get("output").unwrap_or(&Value::Null)), is_error: false })]
            }
            "reasoning" => Vec::new(),
            other => vec![EngineEvent::new(None, EngineEventKind::Unknown { kind: format!("response_item:{other}") })],
        };
        for e in &mut out {
            e.ts = ts;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(v: Value) -> Vec<EngineEvent> {
        CodexParser::new().parse_line(&v.to_string())
    }

    #[test]
    fn session_meta_gives_id_cwd_and_time() {
        let line = json!({"timestamp": "2026-11-30T10:00:00.000Z", "type": "session_meta", "payload": {"id": "abc", "cwd": "/w/x", "timestamp": "2026-11-30T10:00:00.500Z"}}).to_string();
        assert_eq!(session_meta(&line), Some(SessionMeta { id: "abc".into(), cwd: Some("/w/x".into()), timestamp: Some(1_796_032_800_500) }));
        assert!(session_meta("{\"type\":\"response_item\"}").is_none());
        assert!(session_meta("nope").is_none());
    }

    #[test]
    fn user_and_assistant_messages() {
        let u = parse(json!({"timestamp": "2026-11-30T10:00:00.000Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "fix the bug"}]}}));
        assert_eq!(u[0].kind, EngineEventKind::UserText { text: "fix the bug".into() });
        assert_eq!(u[0].ts, Some(1_796_032_800_000));
        let a = parse(json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "done"}]}}));
        assert!(matches!(&a[0].kind, EngineEventKind::AssistantText { text, .. } if text == "done"));
    }

    #[test]
    fn injected_context_and_developer_messages_are_skipped() {
        assert!(parse(json!({"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>\n<cwd>/x</cwd>"}]}})).is_empty());
        assert!(parse(json!({"type": "response_item", "payload": {"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "rules"}]}})).is_empty());
    }

    #[test]
    fn calls_and_outputs() {
        let c = parse(json!({"type": "response_item", "payload": {"type": "function_call", "name": "shell", "arguments": "{\"command\":[\"ls\"]}", "call_id": "c1"}}));
        assert!(matches!(&c[0].kind, EngineEventKind::ToolCall { id, name, input } if id == "c1" && name == "shell" && input["command"][0] == "ls"));
        let o = parse(json!({"type": "response_item", "payload": {"type": "function_call_output", "call_id": "c1", "output": "{\"output\":\"a\\nb\",\"metadata\":{}}"}}));
        assert_eq!(o[0].kind, EngineEventKind::ToolResult { tool_use_id: "c1".into(), content: "a\nb".into(), is_error: false });
        let plain = parse(json!({"type": "response_item", "payload": {"type": "function_call_output", "call_id": "c2", "output": "plain"}}));
        assert!(matches!(&plain[0].kind, EngineEventKind::ToolResult { content, .. } if content == "plain"));
    }

    #[test]
    fn noise_unknown_and_broken_lines() {
        for t in ["event_msg", "turn_context", "session_meta"] {
            assert!(parse(json!({"type": t, "payload": {}})).is_empty(), "{t}");
        }
        assert!(parse(json!({"type": "response_item", "payload": {"type": "reasoning"}})).is_empty());
        assert_eq!(parse(json!({"type": "mystery"}))[0].kind, EngineEventKind::Unknown { kind: "mystery".into() });
        assert_eq!(parse(json!({"type": "response_item", "payload": {"type": "web_search_call"}}))[0].kind, EngineEventKind::Unknown { kind: "response_item:web_search_call".into() });
        assert!(matches!(CodexParser::new().parse_line("{oops")[0].kind, EngineEventKind::Unreadable { .. }));
    }
}
