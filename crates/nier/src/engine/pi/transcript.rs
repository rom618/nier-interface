use crate::engine::claude_code::transcript::{LineParser, parse_timestamp_ms};
use crate::engine::{EngineEvent, EngineEventKind};
use serde_json::Value;
use std::path::{Path, PathBuf};

const NOISE: &[&str] = &["session", "model_change", "thinking_level_change", "usage", "compaction", "context_edit", "label", "session_info", "custom", "branch_summary"];

pub fn sessions_subdir(cwd: &Path) -> String {
    let s = cwd.to_string_lossy();
    let s: String = s.trim_start_matches(['/', '\\']).chars().map(|c| if matches!(c, '/' | '\\' | ':') { '-' } else { c }).collect();
    format!("--{s}--")
}

pub fn session_dir(sessions_root: &Path, cwd: &Path) -> PathBuf {
    sessions_root.join(sessions_subdir(cwd))
}

pub fn session_file(dir: &Path, session_id: &str) -> Option<PathBuf> {
    let suffix = format!("_{session_id}.jsonl");
    std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(&suffix)))
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("text")).filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn stop_reason(raw: &str) -> String {
    match raw {
        "stop" => "end_turn".into(),
        "toolUse" => "tool_use".into(),
        other => other.to_lowercase(),
    }
}

#[derive(Default)]
pub struct PiParser;

impl PiParser {
    pub fn new() -> Self {
        Self
    }
}

impl LineParser for PiParser {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return vec![EngineEvent::new(None, EngineEventKind::Unreadable { message: "line is not JSON".into() })];
        };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        if NOISE.contains(&kind) {
            return Vec::new();
        }
        if kind != "message" {
            return vec![EngineEvent::new(None, EngineEventKind::Unknown { kind: kind.to_string() })];
        }
        let id = v.get("id").and_then(Value::as_str).map(str::to_string);
        let ts = v.get("timestamp").and_then(Value::as_str).and_then(parse_timestamp_ms);
        let m = v.get("message").unwrap_or(&Value::Null);
        let mut out = match m.get("role").and_then(Value::as_str) {
            Some("user") => {
                let text = text_of(m.get("content").unwrap_or(&Value::Null));
                if text.trim().is_empty() { Vec::new() } else { vec![EngineEvent::new(id, EngineEventKind::UserText { text: text.trim().to_string() })] }
            }
            Some("assistant") => assistant(m, id.as_deref()),
            Some("toolResult") => {
                let call = m.get("toolCallId").and_then(Value::as_str).unwrap_or("").to_string();
                vec![EngineEvent::new(id.as_ref().map(|i| format!("{i}:result")), EngineEventKind::ToolResult { tool_use_id: call, content: text_of(m.get("content").unwrap_or(&Value::Null)), is_error: m.get("isError").and_then(Value::as_bool).unwrap_or(false) })]
            }
            Some("system") | None => Vec::new(),
            Some(other) => vec![EngineEvent::new(None, EngineEventKind::Unknown { kind: format!("message:{other}") })],
        };
        for e in &mut out {
            e.ts = ts;
        }
        out
    }
}

fn assistant(m: &Value, id: Option<&str>) -> Vec<EngineEvent> {
    let reason = m.get("stopReason").and_then(Value::as_str).map(stop_reason);
    let mut texts = Vec::new();
    let mut calls = Vec::new();
    if let Some(blocks) = m.get("content").and_then(Value::as_array) {
        for b in blocks {
            match b.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(t) = b.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                        texts.push(t.to_string());
                    }
                }
                Some("toolCall") => {
                    let call_id = b.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                    calls.push(EngineEvent::new(id.map(|i| format!("{i}:tool:{call_id}")), EngineEventKind::ToolCall { id: call_id, name: b.get("name").and_then(Value::as_str).unwrap_or("").to_string(), input: b.get("arguments").cloned().unwrap_or(Value::Null) }));
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    if !texts.is_empty() {
        out.push(EngineEvent::new(id.map(str::to_string), EngineEventKind::AssistantText { text: texts.join("\n\n"), message_id: id.map(str::to_string), stop_reason: reason.clone() }));
    } else if calls.is_empty() && matches!(reason.as_deref(), Some("end_turn" | "error" | "aborted" | "length")) {
        out.push(EngineEvent::new(id.map(str::to_string), EngineEventKind::AssistantText { text: format!("(the model stopped: {})", reason.clone().unwrap_or_default()), message_id: id.map(str::to_string), stop_reason: reason.clone() }));
    }
    let ends_turn = calls.is_empty() && reason.as_deref().is_some_and(|r| r != "tool_use");
    out.extend(calls);
    if let (Some(id), Some(u)) = (id, m.get("usage")) {
        let n = |k: &str| u.get(k).and_then(Value::as_i64).unwrap_or(0);
        out.push(EngineEvent::new(
            format!("usage:{id}"),
            EngineEventKind::Usage { model: m.get("model").and_then(Value::as_str).unwrap_or("").to_string(), input: n("input"), cache_write: n("cacheWrite"), cache_read: n("cacheRead"), output: n("output"), message_id: id.to_string() },
        ));
    }
    if ends_turn {
        out.push(EngineEvent::new(None, EngineEventKind::TurnEnd));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(v: Value) -> Vec<EngineEvent> {
        PiParser::new().parse_line(&v.to_string())
    }

    #[test]
    fn user_text_blocks_and_timestamp() {
        let e = parse(json!({"type": "message", "id": "u1", "timestamp": "2026-11-30T10:00:00.500Z", "message": {"role": "user", "content": [{"type": "text", "text": "hello"}], "timestamp": 1}}));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "hello".into() });
        assert_eq!(e[0].uuid.as_deref(), Some("u1"));
        assert_eq!(e[0].ts, Some(1_796_032_800_500));
        assert_eq!(parse(json!({"type": "message", "id": "u2", "message": {"role": "user", "content": "plain"}}))[0].kind, EngineEventKind::UserText { text: "plain".into() });
    }

    #[test]
    fn assistant_text_calls_and_usage_map_to_claude_shapes() {
        let e = parse(json!({"type": "message", "id": "a1", "message": {"role": "assistant", "model": "qwen", "stopReason": "toolUse",
            "content": [{"type": "thinking", "thinking": "hm"}, {"type": "text", "text": "let me look"}, {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}],
            "usage": {"input": 10, "output": 5, "cacheRead": 100, "cacheWrite": 20, "totalTokens": 135}}}));
        assert_eq!(e.len(), 3);
        assert_eq!(e[0].kind, EngineEventKind::AssistantText { text: "let me look".into(), message_id: Some("a1".into()), stop_reason: Some("tool_use".into()) });
        assert!(matches!(&e[1].kind, EngineEventKind::ToolCall { id, name, input } if id == "c1" && name == "bash" && input["command"] == "ls"));
        assert_eq!(e[2].kind, EngineEventKind::Usage { model: "qwen".into(), input: 10, cache_write: 20, cache_read: 100, output: 5, message_id: "a1".into() });
        let end = parse(json!({"type": "message", "id": "a2", "message": {"role": "assistant", "stopReason": "stop", "content": [{"type": "text", "text": "done"}], "usage": {"input": 1, "output": 1, "cacheRead": 0, "cacheWrite": 0}}}));
        assert!(matches!(&end[0].kind, EngineEventKind::AssistantText { stop_reason: Some(r), .. } if r == "end_turn"));
        assert_eq!(end.last().unwrap().kind, EngineEventKind::TurnEnd);
    }

    #[test]
    fn tool_results_and_empty_final_turns() {
        let e = parse(json!({"type": "message", "id": "t1", "message": {"role": "toolResult", "toolCallId": "c1", "toolName": "bash", "content": [{"type": "text", "text": "a\nb"}], "isError": true}}));
        assert_eq!(e[0].kind, EngineEventKind::ToolResult { tool_use_id: "c1".into(), content: "a\nb".into(), is_error: true });
        let empty = parse(json!({"type": "message", "id": "a3", "message": {"role": "assistant", "stopReason": "aborted", "content": []}}));
        assert!(matches!(&empty[0].kind, EngineEventKind::AssistantText { text, stop_reason: Some(r), .. } if text == "(the model stopped: aborted)" && r == "aborted"));
        assert_eq!(empty[1].kind, EngineEventKind::TurnEnd);
    }

    #[test]
    fn noise_unknown_and_broken_lines() {
        for t in ["session", "model_change", "thinking_level_change", "usage", "compaction"] {
            assert!(parse(json!({"type": t, "id": "x"})).is_empty(), "{t}");
        }
        assert!(parse(json!({"type": "message", "id": "s", "message": {"role": "system", "content": "", "sections": {}}})).is_empty());
        assert_eq!(parse(json!({"type": "mystery", "id": "x"}))[0].kind, EngineEventKind::Unknown { kind: "mystery".into() });
        assert!(matches!(PiParser::new().parse_line("{oops")[0].kind, EngineEventKind::Unreadable { .. }));
    }

    #[test]
    fn session_paths() {
        assert_eq!(sessions_subdir(Path::new("/home/x/claude/issues/a_b")), "--home-x-claude-issues-a_b--");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("2026-11-30T22-01-06-395Z_abc123.jsonl"), "").unwrap();
        assert!(session_file(dir.path(), "abc123").is_some());
        assert!(session_file(dir.path(), "zzz").is_none());
    }
}
