use crate::engine::{ContextRead, EngineEvent, EngineEventKind};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const NOISE_TYPES: &[&str] = &[
    "attachment",
    "api-request",
    "api-request-blob",
    "file-history-snapshot",
    "last-prompt",
    "custom-title",
    "ai-title",
    "agent-name",
    "mode",
    "permission-mode",
    "atis-latch",
    "tools-used",
    "system",
    "summary",
    "file-history-delta",
    "cost-state",
    "queue-operation",
    "call-started",
    "pr-link",
];

pub fn is_noise(kind: &str) -> bool {
    NOISE_TYPES.contains(&kind) || kind.starts_with("api-request")
}

pub fn project_dir_name(cwd: &Path) -> String {
    cwd.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect()
}

const MAX_CONTEXT_READ: u64 = 16 << 20;

pub fn last_main_context(path: &Path) -> Option<ContextRead> {
    last_main_turn(path).map(|(read, _)| read)
}

pub fn last_main_turn(path: &Path) -> Option<(ContextRead, Option<i64>)> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut window: u64 = 1 << 20;
    loop {
        let start = len.saturating_sub(window);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut buf = Vec::new();
        file.by_ref().take(len - start).read_to_end(&mut buf).ok()?;
        let text = String::from_utf8_lossy(&buf);
        let mut lines = text.lines();
        if start > 0 {
            lines.next();
        }
        let found = lines.rev().find_map(|line| {
            let v: Value = serde_json::from_str(line).ok()?;
            let ts = v["timestamp"].as_str().and_then(parse_timestamp_ms);
            if v["type"] == "system" && v["subtype"] == "compact_boundary" {
                return Some((ContextRead { model: String::new(), tokens: 0 }, ts));
            }
            if v["type"] != "assistant" || v["isSidechain"] == true {
                return None;
            }
            let model = v["message"]["model"].as_str().filter(|m| !m.starts_with('<'))?;
            let usage = v["message"].get("usage")?;
            let n = |k: &str| usage.get(k).and_then(Value::as_i64).unwrap_or(0);
            Some((ContextRead { model: model.to_string(), tokens: n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens") }, ts))
        });
        if found.is_some() || start == 0 {
            return found;
        }
        if window >= MAX_CONTEXT_READ {
            return None;
        }
        window = (window * 4).min(MAX_CONTEXT_READ);
    }
}

/// Where the line of the transcript that holds `"uuid":"<uuid>"` starts, searching from the end of the file; the last such line wins.
pub fn line_start_of_uuid(path: &Path, uuid: &str) -> std::io::Result<Option<u64>> {
    const WINDOW: u64 = 4 << 20;
    let needle = format!("\"uuid\":\"{uuid}\"").into_bytes();
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut end = len;
    loop {
        let start = end.saturating_sub(WINDOW);
        let mut buf = vec![0u8; (end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buf)?;
        if let Some(at) = buf.windows(needle.len()).rposition(|w| w == needle.as_slice()) {
            return line_start(&mut file, start + at as u64).map(Some);
        }
        if start == 0 {
            return Ok(None);
        }
        end = start + needle.len() as u64 - 1;
    }
}

fn line_start(file: &mut std::fs::File, pos: u64) -> std::io::Result<u64> {
    const WINDOW: u64 = 1 << 20;
    let mut end = pos;
    loop {
        let start = end.saturating_sub(WINDOW);
        let mut buf = vec![0u8; (end - start) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buf)?;
        if let Some(nl) = buf.iter().rposition(|&b| b == b'\n') {
            return Ok(start + nl as u64 + 1);
        }
        if start == 0 {
            return Ok(0);
        }
        end = start;
    }
}

pub fn project_dir(projects_dir: &Path, cwd: &Path) -> PathBuf {
    projects_dir.join(project_dir_name(cwd))
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn parse_timestamp_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') {
        return None;
    }
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, sec) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let mut ms = 0;
    if b.get(19) == Some(&b'.') {
        let digits: String = s[20..].chars().take_while(|c| c.is_ascii_digit()).take(3).collect();
        ms = format!("{digits:0<3}").parse::<i64>().ok()?;
    }
    Some(((days_from_civil(y, mo, d) * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + ms)
}

pub fn is_harness_text(text: &str) -> bool {
    let t = text.trim();
    t.starts_with("<task-notification>")
        || t.starts_with("<agent-message")
        || t.starts_with("<command-name>")
        || t.starts_with("<command-message>")
        || t.starts_with("Base directory for this skill:")
        || t.starts_with("<local-command-stdout>")
        || t.starts_with("<local-command-caveat>")
        || (t.starts_with("<system-reminder>") && t.ends_with("</system-reminder>"))
}

pub fn command_text(text: &str) -> Option<String> {
    let t = text.trim();
    if !(t.starts_with("<command-name>") || t.starts_with("<command-message>")) {
        return None;
    }
    let name = tag_body(t, "command-name")?.trim();
    if !name.starts_with('/') || name.len() < 2 {
        return None;
    }
    let args = tag_body(t, "command-args").unwrap_or("").trim();
    Some(if args.is_empty() { name.to_string() } else { format!("{name} {args}") })
}

fn tag_body<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = start + text[start..].find(&close)?;
    Some(&text[start..end])
}

fn shell_event(uuid: Option<&str>, text: &str, cwd: Option<&str>) -> Option<EngineEvent> {
    let t = text.trim();
    let kind = if t.starts_with("<bash-input>") && t.ends_with("</bash-input>") {
        EngineEventKind::UserText { text: format!("!{}", tag_body(t, "bash-input")?) }
    } else if t.starts_with("<bash-stdout>") || t.starts_with("<bash-stderr>") {
        EngineEventKind::ShellOutput {
            stdout: tag_body(t, "bash-stdout").unwrap_or("").to_string(),
            stderr: tag_body(t, "bash-stderr").unwrap_or("").to_string(),
            cwd: cwd.map(str::to_string),
        }
    } else {
        return None;
    };
    Some(EngineEvent::new(uuid.map(str::to_string), kind))
}

fn user_event(uuid: Option<&str>, text: &str, task_origin: bool, cwd: Option<&str>) -> EngineEvent {
    if !task_origin && let Some(e) = shell_event(uuid, text, cwd) {
        return e;
    }
    let kind = if task_origin || is_harness_text(text) { EngineEventKind::HarnessText { text: text.to_string() } } else { EngineEventKind::UserText { text: unwrap_pasted(text) } };
    EngineEvent::new(uuid.map(str::to_string), kind)
}

pub fn unwrap_pasted(text: &str) -> String {
    let mut out = text.to_string();
    for tag in ["<pasted_content", "</pasted_content"] {
        while let Some(start) = out.find(tag) {
            let Some(end) = out[start..].find('>') else { break };
            out.replace_range(start..start + end + 1, "");
        }
    }
    out.trim().to_string()
}

fn queued_command(v: &Value, uuid: Option<&str>) -> Vec<EngineEvent> {
    let Some(att) = v.get("attachment") else { return Vec::new() };
    if att.get("type").and_then(Value::as_str) != Some("queued_command") {
        return Vec::new();
    }
    let origin = att.pointer("/origin/kind").and_then(Value::as_str).unwrap_or("human");
    let text = flatten_content(att.get("prompt").unwrap_or(&Value::Null));
    if text.trim().is_empty() {
        return Vec::new();
    }
    vec![user_event(uuid, &text, origin != "human", v.get("cwd").and_then(Value::as_str))]
}

fn system_event(v: &Value, uuid: Option<&str>) -> Vec<EngineEvent> {
    match v.get("subtype").and_then(Value::as_str) {
        Some("compact_boundary") => vec![EngineEvent::new(uuid.map(str::to_string), EngineEventKind::Compacted)],
        Some("turn_duration") => vec![EngineEvent::new(None, EngineEventKind::TurnEnd)],
        _ => Vec::new(),
    }
}

pub fn parse_skill_lines(content: &str) -> Vec<(String, String)> {
    content
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("- ")?;
            let (name, desc) = rest.split_once(':').map(|(n, d)| (n.trim(), d.trim())).unwrap_or((rest.trim(), ""));
            let valid = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'));
            valid.then(|| (name.to_string(), desc.to_string()))
        })
        .collect()
}

fn skill_listing(v: &Value) -> Vec<EngineEvent> {
    let Some(att) = v.get("attachment") else { return Vec::new() };
    if att.get("type").and_then(Value::as_str) != Some("skill_listing") {
        return Vec::new();
    }
    let mut list = att.get("content").and_then(Value::as_str).map(parse_skill_lines).unwrap_or_default();
    if list.is_empty()
        && let Some(names) = att.get("names").and_then(Value::as_array)
    {
        list = names.iter().filter_map(Value::as_str).map(|n| (n.to_string(), String::new())).collect();
    }
    if list.is_empty() {
        return Vec::new();
    }
    vec![EngineEvent::new(None, EngineEventKind::Skills { list })]
}

fn flatten_content(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[derive(Default)]
pub struct Parser {
    usage_seen: HashSet<String>,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn parse_line(&mut self, line: &str) -> Vec<EngineEvent> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return vec![EngineEvent::new(None, EngineEventKind::Unreadable { message: "line is not JSON".into() })];
        };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        let uuid = v.get("uuid").and_then(Value::as_str).map(str::to_string);
        let ts = v.get("timestamp").and_then(Value::as_str).and_then(parse_timestamp_ms);
        if kind == "system" {
            let mut events = system_event(&v, uuid.as_deref());
            for e in &mut events {
                e.ts = ts;
            }
            return events;
        }
        if kind == "attachment" {
            let mut events = queued_command(&v, uuid.as_deref());
            events.extend(skill_listing(&v));
            for e in &mut events {
                e.ts = ts;
            }
            return events;
        }
        if is_noise(kind) {
            return Vec::new();
        }
        let mut events = match kind {
            "user" => self.parse_user(&v, uuid.as_deref()),
            "assistant" => self.parse_assistant(&v, uuid.as_deref()),
            other => vec![EngineEvent::new(None, EngineEventKind::Unknown { kind: other.to_string() })],
        };
        for e in &mut events {
            e.ts = ts;
        }
        events
    }

    fn parse_user(&mut self, v: &Value, uuid: Option<&str>) -> Vec<EngineEvent> {
        if v.get("isMeta").and_then(Value::as_bool).unwrap_or(false) || v.get("isCompactSummary").and_then(Value::as_bool).unwrap_or(false) {
            return Vec::new();
        }
        let content = v.pointer("/message/content").unwrap_or(&Value::Null);
        let task_origin = v.pointer("/origin/kind").and_then(Value::as_str).is_some_and(|k| k != "human");
        let cwd = v.get("cwd").and_then(Value::as_str);
        match content {
            Value::String(text) => vec![user_event(uuid, text, task_origin, cwd)],
            Value::Array(parts) => {
                let mut out = Vec::new();
                let mut texts = Vec::new();
                for part in parts {
                    match part.get("type").and_then(Value::as_str) {
                        Some("tool_result") => {
                            let id = part.get("tool_use_id").and_then(Value::as_str).unwrap_or("").to_string();
                            let result_uuid = uuid.map(|u| format!("{u}:result:{id}"));
                            out.push(EngineEvent::new(
                                result_uuid,
                                EngineEventKind::ToolResult {
                                    tool_use_id: id,
                                    content: flatten_content(part.get("content").unwrap_or(&Value::Null)),
                                    is_error: part.get("is_error").and_then(Value::as_bool).unwrap_or(false),
                                },
                            ));
                        }
                        Some("text") => {
                            if let Some(t) = part.get("text").and_then(Value::as_str) {
                                texts.push(t.to_string());
                            }
                        }
                        _ => {}
                    }
                }
                if !texts.is_empty() {
                    out.insert(0, user_event(uuid, &texts.join("\n"), task_origin, cwd));
                }
                out
            }
            _ => Vec::new(),
        }
    }

    fn parse_assistant(&mut self, v: &Value, uuid: Option<&str>) -> Vec<EngineEvent> {
        let msg = v.get("message").unwrap_or(&Value::Null);
        let message_id = msg.get("id").and_then(Value::as_str).map(str::to_string);
        let stop_reason = msg.get("stop_reason").and_then(Value::as_str).map(str::to_string);
        let mut out = Vec::new();
        let mut texts = Vec::new();
        let mut calls = Vec::new();
        let shown_thinking = v.get("thinkingDisplay").and_then(Value::as_str) == Some("updates");
        if let Some(parts) = msg.get("content").and_then(Value::as_array) {
            for part in parts {
                match part.get("type").and_then(Value::as_str) {
                    Some("thinking") if shown_thinking => {
                        if let Some(t) = part.get("thinking").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()) {
                            texts.push(t.to_string());
                        }
                    }
                    Some("text") => {
                        if let Some(t) = part.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                            texts.push(t.to_string());
                        }
                    }
                    Some("tool_use") => {
                        let id = part.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        calls.push(EngineEvent::new(
                            uuid.map(|u| format!("{u}:tool:{id}")),
                            EngineEventKind::ToolCall { id, name: part.get("name").and_then(Value::as_str).unwrap_or("").to_string(), input: part.get("input").cloned().unwrap_or(Value::Null) },
                        ));
                    }
                    _ => {}
                }
            }
        }
        if !texts.is_empty() {
            out.push(EngineEvent::new(uuid.map(str::to_string), EngineEventKind::AssistantText { text: texts.join("\n\n"), message_id: message_id.clone(), stop_reason }));
        }
        out.extend(calls);
        if let (Some(id), Some(usage)) = (message_id, msg.get("usage"))
            && self.usage_seen.insert(id.clone())
        {
            let n = |k: &str| usage.get(k).and_then(Value::as_i64).unwrap_or(0);
            out.push(EngineEvent::new(
                format!("usage:{id}"),
                EngineEventKind::Usage {
                    model: msg.get("model").and_then(Value::as_str).unwrap_or("").to_string(),
                    input: n("input_tokens"),
                    cache_write: n("cache_creation_input_tokens"),
                    cache_read: n("cache_read_input_tokens"),
                    output: n("output_tokens"),
                    message_id: id,
                },
            ));
        }
        out
    }
}

pub use crate::engine::parse::LineParser;

impl LineParser for Parser {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent> {
        Parser::parse_line(self, line)
    }
}

pub struct Tailer<P: LineParser = Parser> {
    pub path: PathBuf,
    offset: u64,
    partial: Vec<u8>,
    parser: P,
}

impl Tailer<Parser> {
    pub fn new(path: PathBuf) -> Self {
        Self::with_parser(path, Parser::new())
    }

    pub fn starting_at(path: PathBuf, offset: u64) -> Self {
        let mut tailer = Self::with_parser(path, Parser::new());
        tailer.offset = offset;
        tailer
    }
}

impl<P: LineParser> Tailer<P> {
    pub fn with_parser(path: PathBuf, parser: P) -> Self {
        Self { path, offset: 0, partial: Vec::new(), parser }
    }

    pub fn consumed(&self) -> u64 {
        self.offset - self.partial.len() as u64
    }

    pub fn skip_to(&mut self, limit: u64) -> std::io::Result<()> {
        self.read_to(limit).map(|_| ())
    }

    /// Reads and parses up to `limit` bytes of the file, whole lines only.
    pub fn poll_to(&mut self, limit: u64) -> std::io::Result<Vec<EngineEvent>> {
        self.read_to(limit)
    }

    pub fn read_offset(&self) -> u64 {
        self.offset
    }

    pub fn poll(&mut self) -> std::io::Result<Vec<EngineEvent>> {
        self.read_to(u64::MAX)
    }

    pub fn settle(&mut self) -> Vec<EngineEvent> {
        self.parser.settle()
    }

    fn read_to(&mut self, limit: u64) -> std::io::Result<Vec<EngineEvent>> {
        let mut file = std::fs::File::open(&self.path)?;
        let len = file.metadata()?.len();
        if len < self.offset {
            self.offset = 0;
            self.partial.clear();
        }
        let end = len.min(limit);
        if end <= self.offset {
            return Ok(Vec::new());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::new();
        file.take(end - self.offset).read_to_end(&mut buf)?;
        self.offset += buf.len() as u64;
        self.partial.extend_from_slice(&buf);
        let mut events = Vec::new();
        while let Some(pos) = self.partial.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=pos).collect();
            events.extend(LineParser::parse_line(&mut self.parser, &String::from_utf8_lossy(&line)));
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kinds(events: &[EngineEvent]) -> Vec<&EngineEventKind> {
        events.iter().map(|e| &e.kind).collect()
    }

    #[test]
    fn compact_boundary_is_compacted() {
        let mut p = Parser::new();
        let e = p.parse_line(&json!({"type": "system", "subtype": "compact_boundary", "uuid": "c1", "timestamp": "2026-12-02T12:04:55.248Z", "content": "Conversation compacted"}).to_string());
        assert_eq!(kinds(&e), vec![&EngineEventKind::Compacted]);
        assert_eq!(e[0].uuid.as_deref(), Some("c1"));
        let summary = p.parse_line(&json!({"type": "user", "uuid": "c2", "isCompactSummary": true, "message": {"content": "This session is being continued"}}).to_string());
        assert!(summary.is_empty());
        for text in ["<command-name>/compact</command-name>\n <command-message>compact</command-message>", "<local-command-stdout>Compacted</local-command-stdout>", "<command-message>dataviz</command-message>\n<command-name>/dataviz</command-name>\n<command-args>hi</command-args>", "Base directory for this skill: /x\n\n# body", "<local-command-caveat>The command below</local-command-caveat>"] {
            let e = p.parse_line(&json!({"type": "user", "uuid": "c3", "message": {"content": text}}).to_string());
            assert!(matches!(e[0].kind, EngineEventKind::HarnessText { .. }), "{text}");
        }
    }

    #[test]
    fn turn_duration_is_turn_end() {
        let mut p = Parser::new();
        let e = p.parse_line(&json!({"type": "system", "subtype": "turn_duration", "uuid": "t1", "durationMs": 2123}).to_string());
        assert_eq!(kinds(&e), vec![&EngineEventKind::TurnEnd]);
        assert!(p.parse_line(&json!({"type": "system", "subtype": "stop_hook_summary", "uuid": "t2"}).to_string()).is_empty());
    }

    #[test]
    fn skill_listing_gives_names() {
        let mut p = Parser::new();
        let content = "- burn: Sets up unattended work. Use when asked.\n- config: Change device config\n  continued line\n- odd name: skipped\n- bare";
        let e = p.parse_line(&json!({"type": "attachment", "uuid": "s1", "attachment": {"type": "skill_listing", "content": content, "names": ["x"]}}).to_string());
        assert_eq!(
            kinds(&e),
            vec![&EngineEventKind::Skills { list: vec![("burn".into(), "Sets up unattended work. Use when asked.".into()), ("config".into(), "Change device config".into()), ("bare".into(), String::new())] }]
        );
        let e = p.parse_line(&json!({"type": "attachment", "uuid": "s2", "attachment": {"type": "skill_listing", "names": ["a", "b"]}}).to_string());
        assert_eq!(kinds(&e), vec![&EngineEventKind::Skills { list: vec![("a".into(), String::new()), ("b".into(), String::new())] }]);
    }

    #[test]
    fn user_text_string_and_parts() {
        let mut p = Parser::new();
        let e = p.parse_line(&json!({"type": "user", "uuid": "u1", "timestamp": "2026-11-29T10:00:00.250Z", "message": {"role": "user", "content": "hello"}}).to_string());
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].uuid.as_deref(), Some("u1"));
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "hello".into() });
        assert_eq!(e[0].ts, Some(1_795_946_400_250));
        let e = p.parse_line(&json!({"type": "user", "uuid": "u2", "message": {"content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]}}).to_string());
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "a\nb".into() });
    }

    #[test]
    fn pasted_content_wrapper_is_removed() {
        let mut p = Parser::new();
        let wrapped = "\n\n<pasted_content id=\"abc\">\nline one\nline two\n</pasted_content>\n";
        let e = p.parse_line(&json!({"type": "user", "uuid": "u1", "message": {"content": wrapped}}).to_string());
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "line one\nline two".into() });
        let e = p.parse_line(&json!({"type": "user", "uuid": "u2", "message": {"content": [{"type": "text", "text": wrapped}]}}).to_string());
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "line one\nline two".into() });
        assert_eq!(unwrap_pasted("plain"), "plain");
        let real = "<pasted_content id=\"4b9c\">\nYou sort the sessions.\n\nRead the inputs.\nWhen done reply: finished.\n</pasted_content id=\"4b9c\">";
        assert_eq!(unwrap_pasted(real), "You sort the sessions.\n\nRead the inputs.\nWhen done reply: finished.");
        assert_eq!(unwrap_pasted("\n\n<pasted_content id=\"x\">\nbody\n</pasted_content id=\"x\">\n"), "body");
    }

    #[test]
    fn tool_results_inside_user_lines() {
        let mut p = Parser::new();
        let line = json!({"type": "user", "uuid": "u3", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": "ok output"},
            {"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "bad"}], "is_error": true}
        ]}});
        let e = p.parse_line(&line.to_string());
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].kind, EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "ok output".into(), is_error: false });
        assert_eq!(e[1].kind, EngineEventKind::ToolResult { tool_use_id: "t2".into(), content: "bad".into(), is_error: true });
        assert_ne!(e[0].uuid, e[1].uuid);
    }

    #[test]
    fn the_context_is_the_last_main_turn_whatever_sub_agents_wrote_after_it() {
        let line = |side: bool, model: &str, read: i64| {
            let usage = json!({"input_tokens": 2, "cache_creation_input_tokens": 100, "cache_read_input_tokens": read, "output_tokens": 5});
            json!({"type": "assistant", "isSidechain": side, "message": {"id": "m", "model": model, "content": [], "usage": usage}}).to_string()
        };
        let dir = std::env::temp_dir().join(format!("nier-ctx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let body = [
            line(false, "claude-opus-5-5", 900_000),
            line(false, "claude-opus-5-5", 408_000),
            line(true, "claude-haiku-4-5", 184_000),
            line(false, "<synthetic>", 0),
            line(true, "claude-opus-5-5", 5),
        ];
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        assert_eq!(last_main_context(&path), Some(ContextRead { model: "claude-opus-5-5".into(), tokens: 408_102 }));
        let boundary = json!({"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted"}).to_string();
        std::fs::write(&path, [body.join("\n"), boundary.clone()].join("\n") + "\n").unwrap();
        assert_eq!(last_main_context(&path), Some(ContextRead { model: String::new(), tokens: 0 }));
        std::fs::write(&path, [body.join("\n"), boundary, line(false, "claude-opus-5-5", 30_000)].join("\n") + "\n").unwrap();
        assert_eq!(last_main_context(&path), Some(ContextRead { model: "claude-opus-5-5".into(), tokens: 30_102 }));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_last_usage_time_is_the_last_main_turn_timestamp() {
        let line = |side: bool, ts: &str| {
            json!({"type": "assistant", "isSidechain": side, "timestamp": ts, "message": {"model": "claude-opus-5-5", "usage": {"input_tokens": 1}}}).to_string()
        };
        let dir = std::env::temp_dir().join(format!("nier-ctx-ts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let body = [line(false, "2026-12-01T10:00:00.000Z"), line(false, "2026-12-01T10:05:30.250Z"), line(true, "2026-12-01T11:00:00.000Z")];
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        let expected = parse_timestamp_ms("2026-12-01T10:05:30.250Z");
        assert!(expected.is_some());
        assert_eq!(last_main_turn(&path).and_then(|(_, ts)| ts), expected);
        assert_eq!(last_main_turn(&dir.join("missing.jsonl")).and_then(|(_, ts)| ts), None);
        std::fs::write(&path, "{\"type\":\"user\"}\n").unwrap();
        assert_eq!(last_main_turn(&path).and_then(|(_, ts)| ts), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_skill_command_line_is_rebuilt_as_the_text_that_was_typed() {
        assert_eq!(command_text("<command-message>dataviz</command-message>\n<command-name>/dataviz</command-name>\n<command-args>hi there</command-args>").as_deref(), Some("/dataviz hi there"));
        assert_eq!(command_text("<command-name>/compact</command-name>\n <command-message>compact</command-message>").as_deref(), Some("/compact"));
        assert_eq!(command_text("<command-name>/x</command-name><command-args>  </command-args>").as_deref(), Some("/x"));
        assert_eq!(command_text("<local-command-stdout>Compacted</local-command-stdout>"), None);
        assert_eq!(command_text("hello"), None);
    }

    #[test]
    fn a_turn_further_back_than_the_read_cap_is_not_read() {
        let dir = std::env::temp_dir().join(format!("nier-ctx-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let turn = json!({"type": "assistant", "message": {"model": "m", "usage": {"input_tokens": 1}}}).to_string();
        let filler = json!({"type": "user", "message": {"content": "x".repeat(1 << 20)}}).to_string();
        let mut body = vec![turn];
        body.extend((0..17).map(|_| filler.clone()));
        std::fs::write(&path, body.join("\n") + "\n").unwrap();
        assert_eq!(last_main_context(&path), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn assistant_merges_text_parts_and_keeps_tool_calls() {
        let mut p = Parser::new();
        let line = json!({"type": "assistant", "uuid": "a1", "message": {"id": "m1", "model": "haiku", "stop_reason": "tool_use",
            "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": "one"}, {"type": "text", "text": "two"},
                        {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}],
            "usage": {"input_tokens": 3, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 200, "output_tokens": 9}}});
        let e = p.parse_line(&line.to_string());
        let k = kinds(&e);
        assert_eq!(k.len(), 3);
        assert_eq!(*k[0], EngineEventKind::AssistantText { text: "one\n\ntwo".into(), message_id: Some("m1".into()), stop_reason: Some("tool_use".into()) });
        assert!(matches!(k[1], EngineEventKind::ToolCall { name, .. } if name == "Bash"));
        assert_eq!(*k[2], EngineEventKind::Usage { model: "haiku".into(), input: 3, cache_write: 100, cache_read: 200, output: 9, message_id: "m1".into() });
    }

    #[test]
    fn thinking_shown_as_updates_becomes_assistant_text() {
        let mut p = Parser::new();
        let shown = json!({"type": "assistant", "uuid": "a2", "thinkingDisplay": "updates", "message": {"id": "m2", "stop_reason": "tool_use",
            "content": [{"type": "thinking", "thinking": "Yes, Google refuses it.\n\n"}]}});
        let k = p.parse_line(&shown.to_string());
        assert_eq!(k[0].kind, EngineEventKind::AssistantText { text: "Yes, Google refuses it.".into(), message_id: Some("m2".into()), stop_reason: Some("tool_use".into()) });
        let hidden = json!({"type": "assistant", "uuid": "a3", "message": {"id": "m3", "content": [{"type": "thinking", "thinking": "private"}]}});
        assert!(p.parse_line(&hidden.to_string()).is_empty());
    }

    #[test]
    fn usage_counted_once_per_message_id_across_lines() {
        let mut p = Parser::new();
        let mk = |uuid: &str, text: &str| json!({"type": "assistant", "uuid": uuid, "message": {"id": "m9", "model": "x", "content": [{"type": "text", "text": text}], "usage": {"output_tokens": 1}}}).to_string();
        let first = p.parse_line(&mk("a1", "x"));
        let second = p.parse_line(&mk("a2", "y"));
        assert_eq!(first.iter().filter(|e| matches!(e.kind, EngineEventKind::Usage { .. })).count(), 1);
        assert_eq!(second.iter().filter(|e| matches!(e.kind, EngineEventKind::Usage { .. })).count(), 0);
        assert_eq!(second.len(), 1);
    }

    #[test]
    fn bang_command_lines_are_the_command_and_its_output() {
        let mut p = Parser::new();
        let line = |uuid: &str, text: &str| json!({"type": "user", "uuid": uuid, "cwd": "/topics/75", "message": {"role": "user", "content": text}}).to_string();
        let e = p.parse_line(&line("i", "<bash-input>git status</bash-input>"));
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "!git status".into() });
        let e = p.parse_line(&line("o", "<bash-stdout></bash-stdout><bash-stderr>fatal: not a git repository\n</bash-stderr>"));
        assert_eq!(e[0].kind, EngineEventKind::ShellOutput { stdout: String::new(), stderr: "fatal: not a git repository\n".into(), cwd: Some("/topics/75".into()) });
        let e = p.parse_line(&line("o2", "<bash-stdout>a\nb</bash-stdout><bash-stderr></bash-stderr>"));
        assert_eq!(e[0].kind, EngineEventKind::ShellOutput { stdout: "a\nb".into(), stderr: String::new(), cwd: Some("/topics/75".into()) });
        let e = p.parse_line(&line("u", "why does <bash-input>x</bash-input> show?"));
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "why does <bash-input>x</bash-input> show?".into() });
    }

    #[test]
    fn harness_injected_user_lines_are_not_user_text() {
        let mut p = Parser::new();
        let note = "<task-notification>\n<output-file>/tmp/x.output</output-file>\n</task-notification>";
        let e = p.parse_line(&json!({"type": "user", "uuid": "t", "message": {"content": note}}).to_string());
        assert_eq!(e[0].kind, EngineEventKind::HarnessText { text: note.into() });
        let e = p.parse_line(&json!({"type": "user", "uuid": "t2", "origin": {"kind": "task-notification"}, "message": {"content": [{"type": "text", "text": "anything"}]}}).to_string());
        assert_eq!(e[0].kind, EngineEventKind::HarnessText { text: "anything".into() });
        let reminder = "<system-reminder>\nStop hook feedback\n</system-reminder>";
        let e = p.parse_line(&json!({"type": "user", "uuid": "t3", "message": {"content": reminder}}).to_string());
        assert_eq!(e[0].kind, EngineEventKind::HarnessText { text: reminder.into() });
        let e = p.parse_line(&json!({"type": "user", "uuid": "t4", "message": {"content": "a real <system-reminder>x</system-reminder> message"}}).to_string());
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "a real <system-reminder>x</system-reminder> message".into() });
    }

    #[test]
    fn a_message_absorbed_mid_turn_is_a_user_line() {
        let mut p = Parser::new();
        let line = json!({"type": "attachment", "uuid": "q1", "timestamp": "2026-12-01T21:57:10.213Z", "attachment": {"type": "queued_command", "prompt": "do this\nand that", "origin": {"kind": "human"}}});
        let e = p.parse_line(&line.to_string());
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].kind, EngineEventKind::UserText { text: "do this\nand that".into() });
        assert_eq!(e[0].uuid.as_deref(), Some("q1"));
        let note = json!({"type": "attachment", "uuid": "q2", "attachment": {"type": "queued_command", "prompt": "<task-notification>x</task-notification>", "origin": {"kind": "task-notification"}}});
        assert_eq!(p.parse_line(&note.to_string())[0].kind, EngineEventKind::HarnessText { text: "<task-notification>x</task-notification>".into() });
        let peer = json!({"type": "attachment", "uuid": "q4", "attachment": {"type": "queued_command", "prompt": "report", "origin": {"kind": "peer", "from": "a1"}}});
        assert_eq!(p.parse_line(&peer.to_string())[0].kind, EngineEventKind::HarnessText { text: "report".into() });
        let e = p.parse_line(&json!({"type": "user", "uuid": "t5", "message": {"content": "<agent-message from=\"a1\">\nreport\n</agent-message>"}}).to_string());
        assert!(matches!(e[0].kind, EngineEventKind::HarnessText { .. }));
        let other = json!({"type": "attachment", "uuid": "q3", "attachment": {"type": "hook_success"}});
        assert!(p.parse_line(&other.to_string()).is_empty());
    }

    #[test]
    fn noise_is_skipped_and_unknown_is_reported() {
        let mut p = Parser::new();
        for t in ["api-request-blob", "api-request", "file-history-snapshot", "last-prompt", "custom-title", "ai-title", "agent-name", "mode", "permission-mode", "atis-latch", "tools-used", "system", "call-started", "pr-link"] {
            assert!(p.parse_line(&json!({"type": t, "uuid": "n"}).to_string()).is_empty(), "{t}");
        }
        let e = p.parse_line(&json!({"type": "brand-new-thing", "uuid": "n"}).to_string());
        assert_eq!(e[0].kind, EngineEventKind::Unknown { kind: "brand-new-thing".into() });
    }

    #[test]
    fn meta_users_and_bad_lines() {
        let mut p = Parser::new();
        assert!(p.parse_line(&json!({"type": "user", "isMeta": true, "uuid": "m", "message": {"content": "x"}}).to_string()).is_empty());
        assert!(p.parse_line("").is_empty());
        assert!(matches!(p.parse_line("{broken")[0].kind, EngineEventKind::Unreadable { .. }));
    }

    #[test]
    fn tailer_reads_only_complete_lines_and_resumes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        std::fs::write(&path, "{\"type\":\"user\",\"uuid\":\"u1\",\"message\":{\"content\":\"a\"}}\n{\"type\":\"user\",\"uu").unwrap();
        let mut t = Tailer::new(path.clone());
        assert_eq!(t.poll().unwrap().len(), 1);
        assert!(t.poll().unwrap().is_empty());
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"id\":\"u2\",\"message\":{\"content\":\"b\"}}\n").unwrap();
        let e = t.poll().unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].uuid.as_deref(), Some("u2"));
    }

    #[test]
    fn skip_to_reads_without_returning_events_and_consumed_counts_whole_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let line = |id: &str| format!("{{\"type\":\"user\",\"uuid\":\"{id}\",\"message\":{{\"content\":\"a\"}}}}\n");
        std::fs::write(&path, format!("{}{}{{\"type\":\"user\",\"uu", line("u1"), line("u2"))).unwrap();
        let mut t = Tailer::new(path.clone());
        t.skip_to((line("u1").len() + line("u2").len()) as u64).unwrap();
        assert_eq!(t.consumed(), (line("u1").len() + line("u2").len()) as u64);
        assert!(t.poll().unwrap().is_empty());
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(b"id\":\"u3\",\"message\":{\"content\":\"b\"}}\n").unwrap();
        let e = t.poll().unwrap();
        assert_eq!(e.iter().map(|e| e.uuid.clone().unwrap()).collect::<Vec<_>>(), ["u3"]);
    }

    #[test]
    fn the_line_of_a_uuid_is_found_from_the_end_across_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let pad = "p".repeat(3 << 20);
        let line = |id: &str, pad: &str| format!("{{\"type\":\"user\",\"uuid\":\"{id}\",\"parentUuid\":\"before-{id}\",\"pad\":\"{pad}\"}}\n");
        let (first, second, third) = (line("u1", &pad), line("u2", &pad), line("u3", "x"));
        std::fs::write(&path, format!("{first}{second}{third}")).unwrap();
        assert_eq!(line_start_of_uuid(&path, "u1").unwrap(), Some(0));
        assert_eq!(line_start_of_uuid(&path, "u2").unwrap(), Some(first.len() as u64));
        assert_eq!(line_start_of_uuid(&path, "u3").unwrap(), Some((first.len() + second.len()) as u64));
        assert_eq!(line_start_of_uuid(&path, "before-u2").unwrap(), None, "only a line's own uuid counts");
        assert_eq!(line_start_of_uuid(&path, "u").unwrap(), None);
    }

    #[test]
    fn project_dir_encoding() {
        assert_eq!(project_dir_name(Path::new("/home/x/claude/issues/cc_interface")), "-home-x-claude-issues-cc-interface");
    }

    #[test]
    fn timestamp_parsing() {
        assert_eq!(parse_timestamp_ms("1970-01-01T00:00:01Z"), Some(1000));
        assert_eq!(parse_timestamp_ms("2000-03-01T00:00:00.5Z"), Some(951_868_800_500));
        assert_eq!(parse_timestamp_ms("nope"), None);
    }
}
