use super::transcript::{Parser, parse_timestamp_ms, project_dir};
use crate::util::text::clip_chars;
use crate::engine::EngineEventKind;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct SubAgentInfo {
    pub agent_id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub desc: String,
    pub prompt: String,
    pub model: String,
    pub state: String,
    pub started: i64,
    pub ended: Option<i64>,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub background: bool,
    pub now: String,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema, PartialEq)]
pub struct Step {
    pub m: Option<String>,
    pub tool: Option<String>,
    pub arg: Option<String>,
    pub res: Option<String>,
    pub out: Option<String>,
    pub note: Option<String>,
}

pub fn subagents_dir(projects_dir: &Path, cwd: &Path, session: &str) -> PathBuf {
    project_dir(projects_dir, cwd).join(session).join("subagents")
}

fn agent_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(String, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?.strip_prefix("agent-")?.to_string();
            Some((stem, p))
        })
        .collect();
    out.sort();
    out
}

fn tool_arg(input: &Value) -> String {
    for key in ["command", "file_path", "pattern", "description", "prompt", "url", "path"] {
        if let Some(s) = input.get(key).and_then(Value::as_str) {
            return clip_chars(s, 200);
        }
    }
    clip_chars(&input.to_string(), 200)
}

fn summary_of(content: &str) -> String {
    let lines = content.lines().filter(|l| !l.is_empty()).count();
    match lines {
        0 => "no output".into(),
        1 => clip_chars(content.trim(), 40),
        n => format!("{n} lines"),
    }
}

pub fn describe(agent_id: &str, jsonl: &Path) -> Option<SubAgentInfo> {
    describe_active(agent_id, jsonl).map(|(info, _)| info)
}

fn describe_active(agent_id: &str, jsonl: &Path) -> Option<(SubAgentInfo, i64)> {
    let text = std::fs::read_to_string(jsonl).ok()?;
    let meta: Value = std::fs::read_to_string(jsonl.with_extension("meta.json")).ok().and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(Value::Null);
    let mut parser = Parser::new();
    let mut info = SubAgentInfo {
        agent_id: agent_id.to_string(),
        kind: meta.get("agentType").and_then(Value::as_str).unwrap_or("agent").to_string(),
        desc: meta.get("description").and_then(Value::as_str).unwrap_or("").to_string(),
        prompt: String::new(),
        model: meta.get("model").and_then(Value::as_str).unwrap_or("").to_string(),
        state: "running".into(),
        started: 0,
        ended: None,
        tokens: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        background: meta.get("requestNonInteractive").and_then(Value::as_bool).unwrap_or(false),
        now: String::new(),
    };
    let mut last_ts = 0;
    let mut last_active = 0;
    for line in text.lines() {
        if serde_json::from_str::<Value>(line).ok().and_then(|v| v.get("type").and_then(Value::as_str).map(|t| t == "attachment")).unwrap_or(false) {
            continue;
        }
        for e in parser.parse_line(line) {
            if let Some(ts) = e.ts {
                if info.started == 0 {
                    info.started = ts;
                }
                last_ts = ts;
            }
            match e.kind {
                EngineEventKind::UserText { text } if info.prompt.is_empty() => info.prompt = clip_chars(&text, 2000),
                EngineEventKind::AssistantText { text, .. } => {
                    info.now = clip_chars(text.lines().next().unwrap_or(""), 120);
                    last_active = last_ts;
                }
                EngineEventKind::ToolCall { name, input, .. } => {
                    info.now = format!("{name} {}", clip_chars(&tool_arg(&input), 80));
                    last_active = last_ts;
                }
                EngineEventKind::Usage { model, input, cache_write, cache_read, output, .. } => {
                    info.tokens = input + cache_write + cache_read;
                    info.input_tokens += input;
                    info.output_tokens += output;
                    info.cache_read_tokens += cache_read;
                    info.cache_write_tokens += cache_write;
                    if info.model.is_empty() {
                        info.model = model;
                    }
                }
                _ => {}
            }
        }
    }
    if meta.get("finished").and_then(Value::as_bool).unwrap_or(false) {
        info.state = "done".into();
        info.ended = Some(last_ts);
    }
    Some((info, last_active))
}

fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&format!("</{name}>"))? + start;
    Some(text[start..end].trim())
}

fn ended_by_notification(parent: &Path) -> std::collections::HashMap<String, i64> {
    let mut out = std::collections::HashMap::new();
    let Ok(text) = std::fs::read_to_string(parent) else { return out };
    let mut seen = std::collections::HashSet::new();
    let mut pending: Vec<String> = Vec::new();
    let record = |out: &mut std::collections::HashMap<String, i64>, line: &str, ts: i64| {
        if let (Some(id), Some(status)) = (tag(line, "task-id"), tag(line, "status")) {
            if status != "running" {
                let e = out.entry(id.to_string()).or_insert(ts);
                *e = (*e).max(ts);
            }
        }
    };
    for line in text.lines() {
        let notification = line.contains("<task-notification>");
        if !notification && pending.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let ts = v.get("timestamp").and_then(Value::as_str).and_then(parse_timestamp_ms);
        if let Some(ts) = ts {
            for held in pending.drain(..) {
                record(&mut out, &held, ts);
            }
        }
        if !notification {
            continue;
        }
        match ts {
            Some(ts) => record(&mut out, line, ts),
            None if v.get("type").and_then(Value::as_str) == Some("api-request-blob") => {
                if v.get("hash").and_then(Value::as_str).is_some_and(|h| seen.insert(h.to_string())) {
                    pending.push(line.to_string());
                }
            }
            None => {}
        }
    }
    out
}

pub fn list(projects_dir: &Path, cwd: &Path, session: &str) -> Vec<SubAgentInfo> {
    list_in(&subagents_dir(projects_dir, cwd, session))
}

pub fn list_in(dir: &Path) -> Vec<SubAgentInfo> {
    let found: Vec<(SubAgentInfo, i64)> = agent_files(dir).into_iter().filter_map(|(id, p)| describe_active(&id, &p)).collect();
    let ended = if found.iter().any(|(i, _)| i.state == "running") {
        dir.parent().map(|s| ended_by_notification(&s.with_extension("jsonl"))).unwrap_or_default()
    } else {
        Default::default()
    };
    found
        .into_iter()
        .map(|(mut info, last_active)| {
            if let Some(&at) = ended.get(&info.agent_id).filter(|&&at| info.state == "running" && at >= last_active) {
                info.state = "done".into();
                info.ended = Some(at);
            }
            info
        })
        .collect()
}

pub fn dir_of_transcript(transcript_path: &Path) -> PathBuf {
    transcript_path.with_extension("").join("subagents")
}

pub fn transcript(projects_dir: &Path, cwd: &Path, session: &str, agent_id: &str) -> Option<Vec<Step>> {
    transcript_in(&subagents_dir(projects_dir, cwd, session), agent_id)
}

pub fn transcript_in(dir: &Path, agent_id: &str) -> Option<Vec<Step>> {
    if !agent_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let path = dir.join(format!("agent-{agent_id}.jsonl"));
    let text = std::fs::read_to_string(path).ok()?;
    let mut parser = Parser::new();
    let mut steps: Vec<Step> = Vec::new();
    let mut by_tool: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for line in text.lines() {
        for e in parser.parse_line(line) {
            match e.kind {
                EngineEventKind::AssistantText { text, .. } => steps.push(Step { m: Some(text), ..Default::default() }),
                EngineEventKind::ToolCall { id, name, input } => {
                    by_tool.insert(id, steps.len());
                    steps.push(Step { tool: Some(name), arg: Some(tool_arg(&input)), ..Default::default() });
                }
                EngineEventKind::ToolResult { tool_use_id, content, .. } => {
                    if let Some(i) = by_tool.get(&tool_use_id) {
                        steps[*i].res = Some(summary_of(&content));
                        steps[*i].out = Some(clip_chars(&content, 20_000));
                    }
                }
                _ => {}
            }
        }
    }
    Some(steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(dir: &Path) -> PathBuf {
        let sub = dir.join("sess").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let lines = [
            json!({"type": "user", "uuid": "u1", "timestamp": "2026-11-30T10:00:00.000Z", "message": {"content": "find the bug"}}),
            json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-11-30T10:00:05.000Z", "message": {"id": "m1", "model": "haiku", "content": [{"type": "text", "text": "looking"}, {"type": "tool_use", "id": "t1", "name": "Grep", "input": {"pattern": "bug"}}], "usage": {"input_tokens": 10, "cache_read_input_tokens": 100, "output_tokens": 5}}}),
            json!({"type": "user", "uuid": "u2", "timestamp": "2026-11-30T10:00:08.000Z", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "a.rs:1\nb.rs:2"}]}}),
            json!({"type": "assistant", "uuid": "a2", "timestamp": "2026-11-30T10:00:08.000Z", "message": {"id": "m2", "model": "haiku", "content": [], "usage": {"input_tokens": 2, "cache_creation_input_tokens": 30, "cache_read_input_tokens": 120, "output_tokens": 7}}}),
        ];
        std::fs::write(sub.join("agent-abc123.jsonl"), lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        std::fs::write(sub.join("agent-abc123.meta.json"), json!({"agentType": "Explore", "description": "Find the bug", "model": "haiku", "finished": false}).to_string()).unwrap();
        sub
    }

    #[test]
    fn describe_reads_meta_and_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let info = describe("abc123", &sub.join("agent-abc123.jsonl")).unwrap();
        assert_eq!((info.kind.as_str(), info.desc.as_str(), info.model.as_str(), info.state.as_str()), ("Explore", "Find the bug", "haiku", "running"));
        assert_eq!(info.prompt, "find the bug");
        assert_eq!((info.tokens, info.input_tokens, info.output_tokens, info.cache_read_tokens, info.cache_write_tokens), (152, 12, 12, 220, 30));
        assert_eq!(info.now, "Grep bug");
        assert!(info.started > 0 && info.ended.is_none());
        std::fs::write(sub.join("agent-abc123.meta.json"), json!({"agentType": "Explore", "finished": true}).to_string()).unwrap();
        let done = describe("abc123", &sub.join("agent-abc123.jsonl")).unwrap();
        assert_eq!(done.state, "done");
        assert_eq!(done.ended, Some(done.started + 8000));
    }

    #[test]
    fn start_is_the_task_not_the_parent_lines_copied_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let path = sub.join("agent-abc123.jsonl");
        let plain = describe("abc123", &path).unwrap().started;
        let copied = json!({"type": "attachment", "uuid": "x0", "timestamp": "2026-11-30T09:30:00.000Z", "attachment": {"type": "queued_command", "prompt": "an older turn of the parent", "origin": {"kind": "unclassified"}}}).to_string();
        let body = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{copied}\n{body}")).unwrap();
        let info = describe("abc123", &path).unwrap();
        assert!(plain > 0);
        assert_eq!(info.started, plain);
        assert_eq!(info.prompt, "find the bug");
    }

    #[test]
    fn notification_ends_agent_whose_meta_lost_finished() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let note = |ts: &str, id: &str, status: &str| json!({"type": "queue-operation", "timestamp": ts, "content": format!("<task-notification>\n<task-id>{id}</task-id>\n<status>{status}</status>\n</task-notification>")}).to_string();
        let parent = dir.path().join("sess.jsonl");
        std::fs::write(&parent, note("2026-11-30T10:00:03.000Z", "abc123", "completed") + "\n").unwrap();
        assert_eq!(list_in(&sub)[0].state, "running");
        std::fs::write(&parent, [note("2026-11-30T10:00:03.000Z", "abc123", "completed"), note("2026-11-30T10:00:09.000Z", "other", "killed"), note("2026-11-30T10:00:10.000Z", "abc123", "completed")].join("\n")).unwrap();
        let info = &list_in(&sub)[0];
        assert_eq!(info.state, "done");
        assert_eq!(info.ended, Some(info.started + 10_000));
    }

    fn blob_line() -> String {
        let content = "<task-notification>\n<task-id>abc123</task-id>\n<status>killed</status>\n</task-notification>";
        json!({"type": "api-request-blob", "hash": "h1", "message": {"role": "system", "content": content}}).to_string()
    }

    fn request_line(ts: &str) -> String {
        json!({"type": "api-request", "timestamp": ts}).to_string()
    }

    #[test]
    fn blob_notification_is_dated_by_next_timestamped_line() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let parent = dir.path().join("sess.jsonl");
        std::fs::write(&parent, [blob_line(), request_line("2026-11-30T10:00:20.000Z")].join("\n")).unwrap();
        let info = &list_in(&sub)[0];
        assert_eq!(info.state, "done");
        assert_eq!(info.ended, Some(info.started + 20_000));
    }

    #[test]
    fn rewritten_blob_does_not_end_resumed_agent() {
        let dir = tempfile::tempdir().unwrap();
        let sub = fixture(dir.path());
        let message = json!({"id": "m3", "model": "haiku", "content": [{"type": "text", "text": "resumed"}]});
        let late = json!({"type": "assistant", "uuid": "a3", "timestamp": "2026-11-30T10:00:30.000Z", "message": message});
        let path = sub.join("agent-abc123.jsonl");
        let mut body = std::fs::read_to_string(&path).unwrap();
        body.push_str(&(late.to_string() + "\n"));
        std::fs::write(&path, body).unwrap();
        let parent = dir.path().join("sess.jsonl");
        let lines = [blob_line(), request_line("2026-11-30T10:00:20.000Z"), blob_line(), request_line("2026-11-30T10:00:40.000Z")];
        std::fs::write(&parent, lines.join("\n")).unwrap();
        assert_eq!(list_in(&sub)[0].state, "running");
    }

    #[test]
    fn transcript_merges_results_into_tool_steps() {
        let dir = tempfile::tempdir().unwrap();
        fixture(dir.path());
        let cwd = Path::new("/w/x");
        let proj = project_dir(dir.path(), cwd);
        std::fs::create_dir_all(proj.parent().unwrap()).unwrap();
        std::fs::rename(dir.path().join("sess"), {
            std::fs::create_dir_all(&proj).unwrap();
            proj.join("sess")
        })
        .unwrap();
        let steps = transcript(dir.path(), cwd, "sess", "abc123").unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].m.as_deref(), Some("looking"));
        assert_eq!((steps[1].tool.as_deref(), steps[1].arg.as_deref(), steps[1].res.as_deref()), (Some("Grep"), Some("bug"), Some("2 lines")));
        assert!(transcript(dir.path(), cwd, "sess", "../x").is_none());
        assert!(transcript(dir.path(), cwd, "sess", "nope").is_none());
        let by_file = dir_of_transcript(&proj.join("sess.jsonl"));
        assert_eq!(by_file, proj.join("sess").join("subagents"));
        assert_eq!(list_in(&by_file).len(), 1);
        assert_eq!(transcript_in(&by_file, "abc123").unwrap().len(), 2);
    }
}
