use crate::AppState;
use crate::db::events::{self as events_q, NewImported};
use crate::db::transcripts::{self as q, NewTranscript, Seen, TranscriptRow};
use crate::db::{now_ms, topics as topics_q, workers as workers_q};
use crate::engine::claude_code::transcript::parse_timestamp_ms;
use crate::engine::{EngineEvent, EngineEventKind, EngineKind, codex, profile_of, transcript_parser};
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::{EventView, searchable_text};
use crate::services::redact::{self, redact};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use utoipa::ToSchema;

pub const SETTLE_MS: i64 = 10 * 60 * 1000;
pub const MIN_BYTES: i64 = 1024;
pub const CLIP_TOOL_BYTES: usize = 2048;
pub const CLIP_FIRST_USER: usize = 300;
pub const SCAN_INTERVAL_SECS: u64 = 600;
const HEAD_LINES: usize = 40;
const BATCH_LINES: usize = 500;
const INTERNAL_MARKERS: &[&str] = &["[nier-internal]", "[cache-keepalive]"];
const AUTO_CULL: &[&str] = &["empty", "aborted", "internal", "mirror"];
const MIRROR_MARKERS: &[&str] = &["[This conversation was continued from Claude Code session ", "[This conversation was continued from pi session "];

const SEEN_BATCH: usize = 500;
static SCAN_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub engine: &'static str,
    pub session_id: String,
    pub agent_id: String,
    pub path: PathBuf,
    pub start_cwd: Option<String>,
    pub started: i64,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Analysis {
    pub user_msgs: i64,
    pub assistant_msgs: i64,
    pub first_user: Vec<String>,
    pub title: Option<String>,
    pub first_user_internal: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Folders {
    pub entries: Vec<(String, i64)>,
    pub legacy: String,
    pub general: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Job,
    Culled(&'static str),
    Link(i64),
    Unsorted,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema, PartialEq, Eq)]
pub struct Culled {
    pub empty: i64,
    pub aborted: i64,
    pub internal: i64,
    pub mirror: i64,
}

#[derive(Clone, Debug, Default, Serialize, ToSchema, PartialEq, Eq)]
pub struct ScanReport {
    pub dry_run: bool,
    pub found: i64,
    pub linked: i64,
    pub imported_events: i64,
    pub culled: Culled,
    pub redacted_events: i64,
    pub job: i64,
    pub unsorted_groups: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct HistoryEntry {
    pub transcript_id: i64,
    pub engine: String,
    pub session_id: String,
    pub origin: String,
    pub started: i64,
    pub ended: Option<i64>,
    pub title: Option<String>,
    pub user_msgs: i64,
    pub events: i64,
    pub import_state: String,
    pub last_change: Option<i64>,
    pub settles_at: Option<i64>,
}

pub fn import_state(origin: &str, events: i64, user_msgs: i64, fully_read: bool, mtime: Option<i64>, now: i64) -> &'static str {
    if origin != "terminal" || events > 0 || user_msgs == 0 {
        return "done";
    }
    if fully_read {
        return "merged";
    }
    match mtime {
        Some(m) if now - m < SETTLE_MS => "settling",
        _ => "queued",
    }
}

#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ScanIn {
    #[serde(default = "default_true")]
    pub dry_run: bool,
}

fn default_true() -> bool {
    true
}

pub use crate::util::text::clip_bytes_cut as clip_bytes;
pub use crate::util::text::clip_chars;

pub use crate::services::redact::load_private_paths;

pub fn private_forms(state: &AppState) -> ServiceResult<Vec<String>> {
    let home = home_dir();
    Ok(redact::forms(&load_private_paths(&state.config.private_paths_file, &home)?, &home))
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn ms_of(t: std::io::Result<std::time::SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn read_head(path: &Path) -> Vec<Value> {
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let mut reader = BufReader::new(file);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    for _ in 0..HEAD_LINES {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&buf) {
            out.push(v);
        }
    }
    out
}

fn found_of(engine: &'static str, session_id: String, agent_id: String, path: PathBuf, cwd: Option<String>, started: Option<i64>) -> Option<Found> {
    let meta = std::fs::metadata(&path).ok()?;
    let mtime = ms_of(meta.modified());
    Some(Found { engine, session_id, agent_id, path, start_cwd: cwd, started: started.unwrap_or(mtime), size: meta.len() as i64, mtime })
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    v.sort();
    v
}

fn is_jsonl(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "jsonl")
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn claude_head(path: &Path) -> (Option<String>, Option<i64>) {
    let mut cwd = None;
    let mut started = None;
    for v in read_head(path) {
        if cwd.is_none() {
            cwd = v.get("cwd").and_then(Value::as_str).map(str::to_string);
        }
        if started.is_none() {
            started = v.get("timestamp").and_then(Value::as_str).and_then(parse_timestamp_ms);
        }
        if cwd.is_some() && started.is_some() {
            break;
        }
    }
    (cwd, started)
}

fn discover_claude(root: &Path, out: &mut Vec<Found>) {
    for project in sorted_entries(root).into_iter().filter(|p| p.is_dir()) {
        for entry in sorted_entries(&project) {
            if entry.is_file() && is_jsonl(&entry) {
                let (cwd, started) = claude_head(&entry);
                out.extend(found_of(EngineKind::ClaudeCode.id(), stem(&entry), String::new(), entry, cwd, started));
            } else if entry.is_dir() {
                let session = entry.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                for file in sorted_entries(&entry.join("subagents")) {
                    let Some(agent) = stem(&file).strip_prefix("agent-").map(str::to_string) else { continue };
                    if !is_jsonl(&file) {
                        continue;
                    }
                    let (cwd, started) = claude_head(&file);
                    out.extend(found_of(EngineKind::ClaudeCode.id(), session.clone(), agent, file, cwd, started));
                }
            }
        }
    }
}

fn discover_pi(root: &Path, out: &mut Vec<Found>) {
    for dir in sorted_entries(root).into_iter().filter(|p| p.is_dir()) {
        for file in sorted_entries(&dir).into_iter().filter(|p| p.is_file() && is_jsonl(p)) {
            let head = read_head(&file);
            let first = head.iter().find(|v| v.get("type").and_then(Value::as_str) == Some("session"));
            if first.is_some_and(|v| v.get("keepersReprise").is_some()) {
                continue;
            }
            let id = first.and_then(|v| v.get("id").and_then(Value::as_str)).map(str::to_string).unwrap_or_else(|| stem(&file).rsplit('_').next().unwrap_or("").to_string());
            let cwd = first.and_then(|v| v.get("cwd").and_then(Value::as_str)).map(str::to_string);
            let started = first.and_then(|v| v.get("timestamp").and_then(Value::as_str)).and_then(parse_timestamp_ms);
            if id.is_empty() {
                continue;
            }
            out.extend(found_of(EngineKind::Pi.id(), id, String::new(), file, cwd, started));
        }
    }
}

fn discover_codex(root: &Path, out: &mut Vec<Found>) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in sorted_entries(&dir) {
            if entry.is_dir() {
                stack.push(entry);
            } else if is_jsonl(&entry) {
                let meta = std::fs::File::open(&entry).ok().and_then(|f| {
                    let mut r = BufReader::new(f);
                    let mut line = String::new();
                    for _ in 0..HEAD_LINES {
                        line.clear();
                        if r.read_line(&mut line).ok()? == 0 {
                            return None;
                        }
                        if let Some(m) = codex::session_meta(&line) {
                            let copy = serde_json::from_str::<Value>(&line).is_ok_and(|v| v.pointer("/payload/keepersReprise").is_some());
                            return Some((m, copy));
                        }
                    }
                    None
                });
                let (id, cwd, started) = match meta {
                    Some((_, true)) => continue,
                    Some((m, false)) => (m.id, m.cwd, m.timestamp),
                    None => (stem(&entry), None, None),
                };
                out.extend(found_of(EngineKind::Codex.id(), id, String::new(), entry, cwd, started));
            }
        }
    }
}

pub fn discover(cfg: &crate::config::Config) -> Vec<Found> {
    let mut out = Vec::new();
    for profile in crate::engine::profile::profiles() {
        let find: fn(&Path, &mut Vec<Found>) = match profile.kind { EngineKind::ClaudeCode => discover_claude, EngineKind::Pi => discover_pi, EngineKind::Codex => discover_codex, EngineKind::Agy => continue };
        (profile.session_dirs)(cfg).into_iter().for_each(|dir| find(dir, &mut out));
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn first_line_of(text: &str) -> String {
    text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string()
}

pub fn analyze(path: &Path, engine: &str, private: &[String]) -> std::io::Result<Analysis> {
    analyze_from(path, engine, private, 0)
}

pub fn analyze_from(path: &Path, engine: &str, private: &[String], from: u64) -> std::io::Result<Analysis> {
    let file = std::fs::File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut parser = transcript_parser(engine);
    let mut a = Analysis::default();
    let mut custom_title = None;
    let mut ai_title = None;
    let mut buf = Vec::new();
    let mut pos = 0u64;
    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        let line_pos = pos;
        pos += n as u64;
        let line = String::from_utf8_lossy(&buf);
        if ai_title.is_none()
            && line.contains("ai-title")
            && let Ok(v) = serde_json::from_str::<Value>(line.trim())
            && v.get("type").and_then(Value::as_str) == Some("ai-title")
        {
            ai_title = v.get("aiTitle").and_then(Value::as_str).map(|t| clip_chars(&redact("title", t.trim(), private).0, 80)).filter(|t| !t.is_empty());
        }
        if custom_title.is_none()
            && line.contains("custom-title")
            && let Ok(v) = serde_json::from_str::<Value>(line.trim())
            && v.get("type").and_then(Value::as_str) == Some("custom-title")
        {
            custom_title = v.get("customTitle").and_then(Value::as_str).map(|t| clip_chars(&redact("title", t.trim(), private).0, 80)).filter(|t| !t.is_empty());
        }
        let Some(parser) = parser.as_mut() else { continue };
        if line_pos < from {
            continue;
        }
        for e in parser.parse_line(&line) {
            match e.kind {
                EngineEventKind::UserText { text } => {
                    a.user_msgs += 1;
                    if a.user_msgs == 1 {
                        a.first_user_internal = INTERNAL_MARKERS.iter().any(|m| crate::engine::without_app_label(&text).starts_with(m));
                    }
                    if a.first_user.len() < 3 {
                        a.first_user.push(clip_chars(&redact("user_text", &text, private).0, CLIP_FIRST_USER));
                    }
                }
                EngineEventKind::AssistantText { .. } => a.assistant_msgs += 1,
                _ => {}
            }
        }
    }
    a.title = custom_title.or(ai_title).or_else(|| a.first_user.first().map(|t| clip_chars(&first_line_of(t), 80)).filter(|t| !t.is_empty()));
    Ok(a)
}

pub fn in_job(cwd: &str) -> bool {
    Path::new(cwd).ancestors().any(|a| a.join(".job").exists())
}

pub fn topic_for_cwd(cwd: &str, f: &Folders) -> Option<i64> {
    let cwd = cwd.trim_end_matches('/');
    let best = f
        .entries
        .iter()
        .filter_map(|(p, id)| {
            let p = p.trim_end_matches('/');
            (!p.is_empty() && (cwd == p || cwd.starts_with(&format!("{p}/")))).then_some((p.len(), *id))
        })
        .max_by_key(|(len, _)| *len);
    if let Some((_, id)) = best {
        return Some(id);
    }
    let legacy = f.legacy.trim_end_matches('/');
    (!legacy.is_empty() && cwd == legacy).then_some(f.general).flatten()
}

pub fn cull_reason(a: &Analysis, bytes: i64) -> Option<&'static str> {
    if a.first_user_internal {
        Some("internal")
    } else if a.user_msgs == 0 || bytes < MIN_BYTES {
        Some("empty")
    } else if a.user_msgs == 1 && a.assistant_msgs == 0 {
        Some("aborted")
    } else {
        None
    }
}

pub fn classify(a: &Analysis, bytes: i64, cwd: Option<&str>, job: bool, f: &Folders, check_cull: bool) -> Verdict {
    if job {
        return Verdict::Job;
    }
    if check_cull && let Some(r) = cull_reason(a, bytes) {
        return Verdict::Culled(r);
    }
    match cwd.and_then(|c| topic_for_cwd(c, f)) {
        Some(id) => Verdict::Link(id),
        None => Verdict::Unsorted,
    }
}

#[derive(Clone, Debug)]
struct Outcome {
    state: String,
    cull: Option<String>,
    topic_id: Option<i64>,
    thread_id: Option<i64>,
    row_id: Option<i64>,
    cwd: Option<String>,
    sub_of_nier: bool,
}

async fn resolve(state: &AppState, v: &Verdict) -> ServiceResult<(String, Option<String>, Option<i64>, Option<i64>)> {
    Ok(match v {
        Verdict::Job => ("job".into(), None, None, None),
        Verdict::Culled(r) => ("culled".into(), Some((*r).to_string()), None, None),
        Verdict::Unsorted => ("unsorted".into(), None, None, None),
        Verdict::Link(topic) => match q::first_thread(&state.pool, *topic).await? {
            Some(thread) => ("linked".into(), None, Some(*topic), Some(thread)),
            None => match crate::db::topics::moved_to(&state.pool, *topic).await? {
                Some(m) => ("linked".into(), None, Some(m.topic_id), Some(m.thread_id)),
                None => ("unsorted".into(), None, None, None),
            },
        },
    })
}

struct Env {
    private: Vec<String>,
    mirrors: HashSet<String>,
    folders: Folders,
    now: i64,
    apply: bool,
    seen: std::sync::Mutex<Vec<Seen>>,
}

impl Env {
    fn defer_seen(&self, id: i64, path: &str, f: &Found) {
        self.seen.lock().expect("seen lock").push(Seen { id, path: path.to_string(), bytes: f.size, ended: Some(f.mtime) });
    }
}

async fn flush_seen(state: &AppState, env: &Env, min: usize) -> ServiceResult<()> {
    let rows = {
        let mut seen = env.seen.lock().expect("seen lock");
        if seen.is_empty() || seen.len() < min {
            return Ok(());
        }
        std::mem::take(&mut *seen)
    };
    q::touch_seen_many(&state.pool, &rows, env.now).await?;
    Ok(())
}

fn new_row(f: &Found, a: &Analysis, o: &Outcome, origin: &str, parent: Option<i64>, now: i64) -> NewTranscript {
    let first_user = (!a.first_user.is_empty()).then(|| serde_json::to_string(&a.first_user).unwrap_or_default());
    NewTranscript {
        engine: f.engine.to_string(),
        session_id: f.session_id.clone(),
        agent_id: f.agent_id.clone(),
        parent_id: parent,
        path: f.path.to_string_lossy().into_owned(),
        start_cwd: f.start_cwd.clone(),
        origin: origin.to_string(),
        state: o.state.clone(),
        cull_reason: o.cull.clone(),
        topic_id: o.topic_id,
        thread_id: o.thread_id,
        started: f.started,
        ended: Some(f.mtime),
        title: a.title.clone(),
        user_msgs: a.user_msgs,
        bytes: f.size,
        first_user,
        scanned: now,
    }
}

fn outcome_of_row(r: &TranscriptRow) -> Outcome {
    Outcome { state: r.state.clone(), cull: r.cull_reason.clone(), topic_id: r.topic_id, thread_id: r.thread_id, row_id: Some(r.id), cwd: r.start_cwd.clone(), sub_of_nier: false }
}

async fn analyse_file(f: &Found, env: &Env) -> Option<Analysis> {
    let (path, engine, private) = (f.path.clone(), f.engine, env.private.clone());
    match tokio::task::spawn_blocking(move || analyze(&path, engine, &private)).await {
        Ok(Ok(a)) => Some(a),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "transcript unreadable");
            None
        }
        Err(_) => None,
    }
}

pub fn is_mirror_text(text: &str) -> bool {
    let t = text.trim_start();
    MIRROR_MARKERS.iter().any(|m| t.starts_with(m))
}

fn first_user_is_mirror(first_user_json: Option<&str>) -> bool {
    first_user_json.and_then(|j| serde_json::from_str::<Vec<String>>(j).ok()).and_then(|v| v.into_iter().next()).is_some_and(|t| is_mirror_text(&t))
}

pub fn load_mirror_paths(file: &Path) -> HashSet<String> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().map(|o| o.keys().cloned().collect()))
        .unwrap_or_default()
}

fn head_is_mirror(path: &Path, engine: &str) -> bool {
    let Some(mut parser) = transcript_parser(engine) else { return false };
    for v in read_head(path) {
        for e in parser.parse_line(&v.to_string()) {
            if let EngineEventKind::UserText { text } = e.kind {
                return is_mirror_text(&text);
            }
        }
    }
    false
}

pub fn mirror_seed_end(path: &Path, engine: &str) -> std::io::Result<Option<u64>> {
    let mut reader = BufReader::new(std::fs::File::open(path)?);
    let mut buf = Vec::new();
    let mut pos = 0u64;
    let mut first: Option<String> = None;
    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 || buf.last() != Some(&b'\n') {
            return Ok(None);
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&buf) {
            let is_message = crate::engine::profile::is_message_line(engine, &v);
            if is_message {
                let ts = v.get("timestamp").and_then(Value::as_str).unwrap_or_default().to_string();
                match &first {
                    None => first = Some(ts),
                    Some(f) if *f != ts => return Ok(Some(pos)),
                    _ => {}
                }
            }
        }
        pos += n as u64;
    }
}

async fn mirror_step(state: &AppState, env: &Env, f: &Found, existing: Option<&TranscriptRow>) -> ServiceResult<Option<Outcome>> {
    if !profile_of(f.engine).is_some_and(|p| p.mirrors_history) {
        return Ok(None);
    }
    if let Some(r) = existing
        && (r.origin != "terminal" || matches!(r.state.as_str(), "job" | "private") || (r.state == "culled" && !r.cull_reason.as_deref().is_some_and(|c| AUTO_CULL.contains(&c))))
    {
        return Ok(None);
    }
    let path = f.path.to_string_lossy().into_owned();
    let changed = existing.is_none_or(|r| r.bytes != f.size);
    let marked = if changed {
        let (p, engine) = (f.path.clone(), f.engine);
        tokio::task::spawn_blocking(move || head_is_mirror(&p, engine)).await.unwrap_or(false)
    } else {
        existing.is_some_and(|r| first_user_is_mirror(r.first_user.as_deref()))
    };
    if !(marked || env.mirrors.contains(&path)) {
        return Ok(None);
    }
    let existing_seed = match existing {
        Some(r) => q::mirror_seed_end(&state.pool, r.id).await?,
        None => None,
    };
    if !changed && existing_seed.is_some() {
        return Ok(None);
    }
    let cwd = f.start_cwd.clone().or_else(|| existing.and_then(|r| r.start_cwd.clone()));
    if cwd.as_deref().is_some_and(in_job) {
        return Ok(None);
    }
    let (p, engine) = (f.path.clone(), f.engine);
    let seed = match tokio::task::spawn_blocking(move || mirror_seed_end(&p, engine)).await {
        Ok(Ok(s)) => s,
        _ => return Ok(existing.map(outcome_of_row)),
    };
    let end = seed.unwrap_or(f.size as u64);
    let (p, engine, private) = (f.path.clone(), f.engine, env.private.clone());
    let analysis = match tokio::task::spawn_blocking(move || analyze_from(&p, engine, &private, seed.unwrap_or(0))).await {
        Ok(Ok(a)) => a,
        _ => return Ok(existing.map(outcome_of_row)),
    };
    let keep_linked = seed.is_some() && existing.is_some_and(|r| r.state == "linked");
    let mut o = if keep_linked {
        outcome_of_row(existing.expect("linked row exists"))
    } else {
        let verdict = match seed {
            None => Verdict::Culled("mirror"),
            Some(_) => classify(&analysis, f.size, cwd.as_deref(), false, &env.folders, true),
        };
        let (st, cull, topic_id, thread_id) = resolve(state, &verdict).await?;
        Outcome { state: st, cull, topic_id, thread_id, row_id: existing.map(|r| r.id), cwd: cwd.clone(), sub_of_nier: false }
    };
    if env.apply {
        let mut f2 = f.clone();
        f2.start_cwd = cwd;
        let row = q::upsert(&state.pool, &new_row(&f2, &analysis, &o, "terminal", existing.and_then(|r| r.parent_id), env.now)).await?;
        o.row_id = Some(row.id);
        let first_time = existing_seed.is_none();
        if (first_time && existing.is_some()) || o.state == "culled" {
            events_q::delete_of_transcript(&state.pool, row.id).await?;
        }
        q::set_state(&state.pool, row.id, &o.state, o.cull.as_deref(), o.topic_id, o.thread_id).await?;
        if o.state == "linked" {
            let offset = if first_time { end as i64 } else { row.imported_offset.max(end as i64) };
            q::advance_offset(&state.pool, row.id, offset).await?;
        }
        q::set_mirror_seed_end(&state.pool, row.id, end as i64).await?;
        if let Some(r) = existing
            && first_time
            && r.state == "linked"
        {
            record_mirror(state, r, seed.is_none()).await?;
        }
    }
    Ok(Some(o))
}

async fn process_main(state: &AppState, env: &Env, f: &Found) -> ServiceResult<Option<Outcome>> {
    let existing = q::find(&state.pool, f.engine, &f.session_id, "").await?;
    let path = f.path.to_string_lossy().into_owned();
    if let Some(row) = &existing
        && row.origin == "nier"
    {
        if env.apply {
            env.defer_seen(row.id, &path, f);
        }
        return Ok(Some(outcome_of_row(row)));
    }
    if existing.is_none()
        && let Some((thread, topic)) = q::nier_session_thread(&state.pool, &f.session_id).await?
    {
        let cwd = f.start_cwd.clone().unwrap_or_default();
        if env.apply {
            q::upsert_nier(&state.pool, f.engine, &f.session_id, topic, thread, &cwd, env.now).await?;
            if let Some(row) = q::find(&state.pool, f.engine, &f.session_id, "").await? {
                env.defer_seen(row.id, &path, f);
                return Ok(Some(outcome_of_row(&row)));
            }
        }
        return Ok(Some(Outcome { state: "linked".into(), cull: None, topic_id: Some(topic), thread_id: Some(thread), row_id: None, cwd: f.start_cwd.clone(), sub_of_nier: false }));
    }
    if let Some(o) = mirror_step(state, env, f, existing.as_ref()).await? {
        return Ok(Some(o));
    }
    let reopened = existing.as_ref().is_some_and(|r| r.state == "private");
    let grew = reopened || existing.as_ref().is_none_or(|r| r.bytes != f.size);
    let sticky = existing.as_ref().is_some_and(|r| r.state == "job" || (r.state == "culled" && !r.cull_reason.as_deref().is_some_and(|c| AUTO_CULL.contains(&c))));
    if let Some(row) = &existing
        && (sticky || !grew && row.state != "unsorted")
    {
        if env.apply {
            env.defer_seen(row.id, &path, f);
        }
        return Ok(Some(outcome_of_row(row)));
    }
    let (analysis, analysed) = if grew {
        match analyse_file(f, env).await {
            Some(a) => (a, true),
            None => return Ok(existing.as_ref().map(outcome_of_row)),
        }
    } else {
        let row = existing.as_ref().expect("unchanged unsorted row exists");
        (Analysis { user_msgs: row.user_msgs, ..Analysis::default() }, false)
    };
    let cwd = f.start_cwd.clone().or_else(|| existing.as_ref().and_then(|r| r.start_cwd.clone()));
    let job = cwd.as_deref().is_some_and(in_job);
    if let Some(row) = &existing
        && row.state == "linked"
    {
        let o = outcome_of_row(row);
        if env.apply && analysed {
            q::upsert(&state.pool, &new_row(f, &analysis, &o, &row.origin, row.parent_id, env.now)).await?;
        }
        return Ok(Some(o));
    }
    let verdict = classify(&analysis, f.size, cwd.as_deref(), job, &env.folders, analysed);
    let (st, cull, topic_id, thread_id) = resolve(state, &verdict).await?;
    let mut o = Outcome { state: st, cull, topic_id, thread_id, row_id: existing.as_ref().map(|r| r.id), cwd, sub_of_nier: false };
    if env.apply {
        if analysed {
            let mut f2 = f.clone();
            f2.start_cwd = o.cwd.clone();
            let row = q::upsert(&state.pool, &new_row(&f2, &analysis, &o, "terminal", None, env.now)).await?;
            o.row_id = Some(row.id);
        } else if let Some(row) = &existing {
            env.defer_seen(row.id, &path, f);
        }
        if let Some(id) = o.row_id {
            q::set_state(&state.pool, id, &o.state, o.cull.as_deref(), o.topic_id, o.thread_id).await?;
            if reopened {
                q::advance_offset(&state.pool, id, 0).await?;
            }
        }
    }
    Ok(Some(o))
}

async fn process_sub(state: &AppState, env: &Env, f: &Found, parent: Option<&Outcome>) -> ServiceResult<Option<Outcome>> {
    let existing = q::find(&state.pool, f.engine, &f.session_id, &f.agent_id).await?;
    let parent_row = match parent {
        Some(p) => p.clone(),
        None => match q::find(&state.pool, f.engine, &f.session_id, "").await? {
            Some(r) => outcome_of_row(&r),
            None => Outcome { state: "unsorted".into(), cull: None, topic_id: None, thread_id: None, row_id: None, cwd: f.start_cwd.clone(), sub_of_nier: false },
        },
    };
    let nier_parent = match parent_row.row_id {
        Some(id) => q::get(&state.pool, id).await?.is_some_and(|r| r.origin == "nier"),
        None => false,
    };
    let origin = if nier_parent || existing.as_ref().is_some_and(|r| r.origin == "nier") { "nier" } else { "terminal" };
    let reopened = existing.as_ref().is_some_and(|r| r.state == "private");
    let mut o = if parent_row.state == "unsorted" && parent_row.cwd.is_none() {
        Outcome { cwd: f.start_cwd.clone(), ..parent_row.clone() }
    } else {
        parent_row.clone()
    };
    o.row_id = existing.as_ref().map(|r| r.id);
    o.sub_of_nier = origin == "nier";
    if env.apply {
        let a = Analysis::default();
        let mut f2 = f.clone();
        f2.start_cwd = f.start_cwd.clone().or_else(|| existing.as_ref().and_then(|r| r.start_cwd.clone()));
        let mut row_new = new_row(&f2, &a, &o, origin, parent_row.row_id, env.now);
        if let Some(r) = &existing {
            row_new.user_msgs = r.user_msgs;
            row_new.first_user = None;
            row_new.title = r.title.clone();
        }
        let row = q::upsert(&state.pool, &row_new).await?;
        q::set_state(&state.pool, row.id, &o.state, o.cull.as_deref(), o.topic_id, o.thread_id).await?;
        if reopened {
            q::advance_offset(&state.pool, row.id, 0).await?;
        }
        o.row_id = Some(row.id);
    }
    Ok(Some(o))
}

fn tally(report: &mut ScanReport, o: &Outcome, groups: &mut HashSet<Option<String>>, is_main: bool) {
    match o.state.as_str() {
        "linked" => report.linked += 1,
        "job" => report.job += 1,
        "culled" => match o.cull.as_deref() {
            Some("empty") => report.culled.empty += 1,
            Some("aborted") => report.culled.aborted += 1,
            Some("internal") => report.culled.internal += 1,
            Some("mirror") => report.culled.mirror += 1,
            _ => {}
        },
        "unsorted" if is_main => {
            groups.insert(o.cwd.clone());
        }
        _ => {}
    }
}

pub struct Batch {
    pub events: Vec<(u64, usize, EngineEvent)>,
    pub end: u64,
}

pub fn read_batch(path: &Path, engine: &str, offset: u64, max_lines: usize) -> std::io::Result<Batch> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let offset = if len < offset { 0 } else { offset };
    file.seek(SeekFrom::Start(offset))?;
    let mut reader = BufReader::new(file.take(len.saturating_sub(offset)));
    let mut parser = transcript_parser(engine);
    let mut events = Vec::new();
    let mut pos = offset;
    let mut buf = Vec::new();
    for _ in 0..max_lines {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf)?;
        if n == 0 || buf.last() != Some(&b'\n') {
            break;
        }
        if let Some(p) = parser.as_mut() {
            for (i, e) in p.parse_line(&String::from_utf8_lossy(&buf)).into_iter().enumerate() {
                events.push((pos, i, e));
            }
        }
        pos += n as u64;
    }
    Ok(Batch { events, end: pos })
}

fn clip_input(input: &Value) -> Value {
    let s = input.to_string();
    if s.len() <= CLIP_TOOL_BYTES { input.clone() } else { Value::String(clip_bytes(&s, CLIP_TOOL_BYTES)) }
}

pub struct Imported {
    pub kind: &'static str,
    pub role: &'static str,
    pub body: Value,
    pub uuid: String,
    pub ts: i64,
    pub redacted: bool,
}

pub fn imported_event(e: &EngineEvent, row: &TranscriptRow, line_offset: u64, idx: usize, paths: &[String]) -> Option<Imported> {
    let (kind, role, body) = match &e.kind {
        EngineEventKind::UserText { text } => ("user_text", "user", json!({"text": text})),
        EngineEventKind::AssistantText { text, message_id, .. } => ("assistant_text", "assistant", json!({"text": text, "message_id": message_id})),
        EngineEventKind::ToolCall { id, name, input } => ("tool_call", "assistant", json!({"id": id, "name": name, "input": input})),
        EngineEventKind::ToolResult { tool_use_id, content, is_error } => ("tool_result", "tool", json!({"tool_use_id": tool_use_id, "content": content, "is_error": is_error})),
        EngineEventKind::ShellOutput { stdout, stderr, cwd } => ("shell_output", "tool", json!({"stdout": clip_bytes(stdout, CLIP_TOOL_BYTES), "stderr": clip_bytes(stderr, CLIP_TOOL_BYTES), "cwd": cwd})),
        _ => return None,
    };
    let (mut body, redacted) = redact::redact_body(kind, &body, paths);
    if kind == "tool_call" && !redacted {
        body["input"] = clip_input(&body["input"]);
    }
    if kind == "tool_result" && !redacted {
        let clipped = clip_bytes(body["content"].as_str().unwrap_or_default(), CLIP_TOOL_BYTES);
        body["content"] = Value::String(clipped);
    }
    let uuid = match &e.uuid {
        Some(u) if profile_of(&row.engine).is_some_and(|p| p.bare_uuids) => u.clone(),
        Some(u) => format!("{}:{}:{u}", row.engine, row.session_id),
        None => format!("imp:{}:{line_offset}:{idx}", row.id),
    };
    Some(Imported { kind, role, body, uuid, ts: e.ts.unwrap_or(row.started), redacted })
}

pub async fn import(state: &AppState, row: &TranscriptRow, now: i64, paths: &[String]) -> ServiceResult<(i64, i64)> {
    let (Some(topic_id), Some(thread_id)) = (row.topic_id, row.thread_id) else { return Ok((0, 0)) };
    if row.state != "linked" || row.origin != "terminal" || row.path.is_empty() {
        return Ok((0, 0));
    }
    let path = PathBuf::from(&row.path);
    let Ok(meta) = std::fs::metadata(&path) else { return Ok((0, 0)) };
    if now - ms_of(meta.modified()) < SETTLE_MS {
        return Ok((0, 0));
    }
    let mut offset = if (meta.len() as i64) < row.imported_offset { 0 } else { row.imported_offset as u64 };
    let mut inserted = 0;
    let mut redacted = 0;
    loop {
        let (p, engine, off) = (path.clone(), row.engine.clone(), offset);
        let batch = match tokio::task::spawn_blocking(move || read_batch(&p, &engine, off, BATCH_LINES)).await {
            Ok(Ok(b)) => b,
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "transcript import read failed");
                break;
            }
            Err(_) => break,
        };
        for (line_offset, idx, e) in &batch.events {
            let Some(ev) = imported_event(e, row, *line_offset, *idx, paths) else { continue };
            let body_json = ev.body.to_string();
            let fts = if row.agent_id.is_empty() { searchable_text(ev.kind, &ev.body) } else { None };
            let new = NewImported { thread_id, topic_id, transcript_id: row.id, ts: ev.ts, kind: ev.kind, role: ev.role, body_json: &body_json, source_uuid: &ev.uuid, fts_text: fts.as_deref() };
            if events_q::insert_imported(&state.pool, &new).await?.is_some() {
                inserted += 1;
                redacted += i64::from(ev.redacted);
            }
        }
        if batch.end == offset {
            break;
        }
        offset = batch.end;
        q::advance_offset(&state.pool, row.id, offset as i64).await?;
    }
    Ok((inserted, redacted))
}

pub async fn scan(state: &AppState, dry_run: bool) -> ServiceResult<ScanReport> {
    let private = private_forms(state)?;
    let _guard = SCAN_LOCK.lock().await;
    let now = now_ms();
    let cfg = state.config.clone();
    let found = tokio::task::spawn_blocking(move || discover(&cfg)).await.map_err(|e| ServiceError::Internal(e.to_string()))?;
    let folders = Folders { entries: q::folder_map(&state.pool).await?, legacy: state.config.legacy_issues_dir.as_deref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), general: crate::db::topics::general_topic(&state.pool).await?.map(|t| t.id) };
    let mirrors = load_mirror_paths(&state.config.mirrors_file);
    let env = Env { private, folders, mirrors, now, apply: !dry_run, seen: std::sync::Mutex::new(Vec::new()) };
    let mut report = ScanReport { dry_run, found: found.len() as i64, ..ScanReport::default() };
    let mut groups: HashSet<Option<String>> = HashSet::new();
    let mut mains: HashMap<(String, String), Outcome> = HashMap::new();
    for f in found.iter().filter(|f| f.agent_id.is_empty()) {
        if let Some(o) = process_main(state, &env, f).await? {
            tally(&mut report, &o, &mut groups, true);
            mains.insert((f.engine.to_string(), f.session_id.clone()), o);
        }
        flush_seen(state, &env, SEEN_BATCH).await?;
    }
    flush_seen(state, &env, 1).await?;
    for f in found.iter().filter(|f| !f.agent_id.is_empty()) {
        let parent = mains.get(&(f.engine.to_string(), f.session_id.clone()));
        if let Some(o) = process_sub(state, &env, f, parent).await? {
            tally(&mut report, &o, &mut groups, false);
        }
    }
    report.unsorted_groups = groups.len() as i64;
    if !dry_run {
        for row in q::importable(&state.pool).await? {
            let (inserted, redacted) = import(state, &row, now, &env.private).await?;
            report.imported_events += inserted;
            report.redacted_events += redacted;
        }
    }
    Ok(report)
}

pub async fn record_nier_session(state: &AppState, worker_id: i64, session: &str) {
    let Ok(Some(worker)) = workers_q::get(&state.pool, worker_id).await else { return };
    if !profile_of(&worker.engine).is_some_and(|p| p.records_sessions) {
        return;
    }
    let Ok(Some(thread)) = topics_q::get_thread(&state.pool, worker.thread_id).await else { return };
    let Ok(Some(topic)) = topics_q::get_topic(&state.pool, thread.topic_id).await else { return };
    if let Err(e) = q::upsert_nier(&state.pool, &worker.engine, session, topic.id, thread.id, &topic.folder, now_ms()).await {
        tracing::warn!(error = %e, "nier transcript row not saved");
    }
}

pub async fn history(state: &AppState, thread_id: i64) -> ServiceResult<Vec<HistoryEntry>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let mut out = Vec::new();
    let now = now_ms();
    for r in q::list_for_thread(&state.pool, thread_id).await?.into_iter().filter(|r| r.origin == "terminal") {
        let events = events_q::count_of_transcript(&state.pool, r.id).await?;
        let mtime = std::fs::metadata(&r.path).ok().map(|m| ms_of(m.modified()));
        let fully_read = r.imported_offset >= r.bytes && r.bytes > 0;
        let state = import_state(&r.origin, events, r.user_msgs, fully_read, mtime, now);
        let last_change = (state != "done" && state != "merged").then_some(mtime.or(r.ended)).flatten();
        let settles_at = (state == "settling").then(|| mtime.map(|m| m + SETTLE_MS)).flatten();
        out.push(HistoryEntry { transcript_id: r.id, engine: r.engine, session_id: r.session_id, origin: r.origin, started: r.started, ended: r.ended, title: r.title, user_msgs: r.user_msgs, events, import_state: state.to_string(), last_change, settles_at });
    }
    Ok(out)
}

pub async fn events(state: &AppState, transcript_id: i64, after: Option<i64>, limit: Option<i64>) -> ServiceResult<Vec<EventView>> {
    q::get(&state.pool, transcript_id).await?.ok_or(ServiceError::NotFound)?;
    let limit = limit.unwrap_or(200).clamp(1, 500);
    Ok(events_q::events_of_transcript(&state.pool, transcript_id, after.unwrap_or(0), limit).await?.into_iter().map(EventView::from).collect())
}

pub fn spawn_scanner(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut disabled_logged = false;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            match scan(&state, false).await {
                Ok(r) => {
                    disabled_logged = false;
                    tracing::info!(found = r.found, linked = r.linked, imported = r.imported_events, redacted = r.redacted_events, unsorted_groups = r.unsorted_groups, "transcript scan");
                }
                Err(ServiceError::Conflict(msg)) => {
                    if !disabled_logged {
                        tracing::info!("transcript scan disabled: {msg}");
                        disabled_logged = true;
                    }
                }
                Err(e) => tracing::warn!(error = %e, "transcript scan failed"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(SCAN_INTERVAL_SECS)).await;
        }
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RowSnap {
    pub id: i64,
    pub state: String,
    pub cull_reason: Option<String>,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub imported_offset: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Before {
    pub rows: Vec<RowSnap>,
}

pub fn snap(r: &TranscriptRow) -> RowSnap {
    RowSnap { id: r.id, state: r.state.clone(), cull_reason: r.cull_reason.clone(), topic_id: r.topic_id, thread_id: r.thread_id, imported_offset: r.imported_offset }
}

pub async fn record_mirror(state: &AppState, row: &TranscriptRow, culled: bool) -> ServiceResult<()> {
    let before = Before { rows: vec![snap(row)] };
    let (action, summary) = if culled {
        ("cull_session", format!("culled session {}: a mirror made by agent-resume", row.id))
    } else {
        ("trim_mirror", format!("session {}: the mirrored seed is dropped, only turns added after it stay", row.id))
    };
    crate::services::change_log::record_external(state, None, action, None, &before, &summary, vec![], "scan", None).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn import_state_tells_a_busy_terminal_session_from_an_imported_one() {
        let now = 10 * SETTLE_MS;
        assert_eq!(import_state("terminal", 0, 14, false, Some(now - 1000), now), "settling");
        assert_eq!(import_state("terminal", 0, 14, false, Some(now - SETTLE_MS - 1), now), "queued");
        assert_eq!(import_state("terminal", 0, 14, false, None, now), "queued");
        assert_eq!(import_state("terminal", 30, 14, false, Some(now - 1000), now), "done");
        assert_eq!(import_state("terminal", 30, 14, true, Some(now - 1000), now), "done");
        assert_eq!(import_state("terminal", 0, 0, true, Some(now - 1000), now), "done");
        assert_eq!(import_state("nier", 0, 3, true, Some(now - 1000), now), "done");
        assert_eq!(import_state("terminal", 0, 14, true, Some(now - 1000), now), "merged");
        assert_eq!(import_state("terminal", 0, 14, true, None, now), "merged");
    }

    use super::*;

    fn folders() -> Folders {
        Folders { entries: vec![("/i/alpha".into(), 1), ("/i/alpha/deep".into(), 2), ("/i/beta/".into(), 3)], legacy: "/i".into(), general: Some(9) }
    }

    fn write(dir: &Path, name: &str, lines: &[Value]) -> PathBuf {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        p
    }

    fn user(text: &str) -> Value {
        json!({"type": "user", "uuid": format!("u-{text}"), "message": {"content": text}})
    }

    fn assistant(text: &str) -> Value {
        json!({"type": "assistant", "uuid": format!("a-{text}"), "message": {"id": "m", "content": [{"type": "text", "text": text}]}})
    }

    #[test]
    fn clips_by_chars_and_bytes() {
        assert_eq!(clip_chars("abcdef", 3), "abc...");
        assert_eq!(clip_chars("abc", 3), "abc");
        assert_eq!(clip_bytes("abc", 2), "ab\n[cut]");
        assert_eq!(clip_bytes("\u{e9}\u{e9}", 3), "\u{e9}\n[cut]");
        assert_eq!(clip_bytes("ab", 5), "ab");
    }

    #[test]
    fn private_paths_file_is_required_and_expanded() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.txt");
        assert!(matches!(load_private_paths(&file, Path::new("/h")), Err(ServiceError::Conflict(_))));
        std::fs::write(&file, "# c\n\n~/Media\n/abs/path/\n~\n").unwrap();
        assert_eq!(load_private_paths(&file, Path::new("/h")).unwrap(), vec!["/h/Media", "/abs/path", "/h"]);
        std::fs::write(&file, "").unwrap();
        assert!(load_private_paths(&file, Path::new("/h")).unwrap().is_empty());
    }

    #[test]
    fn longest_folder_prefix_wins_and_names_do_not_match_by_prefix() {
        let f = folders();
        assert_eq!(topic_for_cwd("/i/alpha", &f), Some(1));
        assert_eq!(topic_for_cwd("/i/alpha/spike/work", &f), Some(1));
        assert_eq!(topic_for_cwd("/i/alpha/deep/x", &f), Some(2));
        assert_eq!(topic_for_cwd("/i/alpha2", &f), None);
        assert_eq!(topic_for_cwd("/i/beta", &f), Some(3));
        assert_eq!(topic_for_cwd("/i/", &f), Some(9));
        assert_eq!(topic_for_cwd("/i", &f), Some(9));
        assert_eq!(topic_for_cwd("/elsewhere", &f), None);
        let none = Folders { general: None, ..folders() };
        assert_eq!(topic_for_cwd("/i", &none), None);
    }

    #[test]
    fn cull_reasons_in_order() {
        let a = Analysis { user_msgs: 2, assistant_msgs: 1, ..Analysis::default() };
        assert_eq!(cull_reason(&a, 5000), None);
        assert_eq!(cull_reason(&a, 100), Some("empty"));
        assert_eq!(cull_reason(&Analysis::default(), 5000), Some("empty"));
        assert_eq!(cull_reason(&Analysis { user_msgs: 1, ..Analysis::default() }, 5000), Some("aborted"));
        assert_eq!(cull_reason(&Analysis { user_msgs: 3, assistant_msgs: 3, first_user_internal: true, ..Analysis::default() }, 5000), Some("internal"));
    }

    #[test]
    fn classify_order_is_job_cull_link_unsorted() {
        let f = folders();
        let good = Analysis { user_msgs: 2, assistant_msgs: 2, ..Analysis::default() };
        assert_eq!(classify(&good, 5000, Some("/i/alpha"), false, &f, true), Verdict::Link(1));
        assert_eq!(classify(&good, 5000, Some("/x"), false, &f, true), Verdict::Unsorted);
        assert_eq!(classify(&good, 5000, None, false, &f, true), Verdict::Unsorted);
        assert_eq!(classify(&good, 5000, Some("/i/alpha"), true, &f, true), Verdict::Job);
        assert_eq!(classify(&Analysis::default(), 10, Some("/i/alpha"), false, &f, true), Verdict::Culled("empty"));
        assert_eq!(classify(&Analysis::default(), 10, Some("/i/alpha"), false, &f, false), Verdict::Link(1));
    }

    #[test]
    fn job_folder_is_found_up_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("acme/repo/sub")).unwrap();
        std::fs::write(dir.path().join("acme/.job"), "").unwrap();
        assert!(in_job(&dir.path().join("acme/repo/sub").to_string_lossy()));
        assert!(in_job(&dir.path().join("acme").to_string_lossy()));
        assert!(!in_job(&dir.path().join("other").to_string_lossy()));
    }

    #[test]
    fn analyze_counts_titles_and_flags_internal() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), "a.jsonl", &[json!({"type": "custom-title", "customTitle": "The title"}), user("first question\nmore"), assistant("an answer"), user("second"), user("third"), user("fourth")]);
        let a = analyze(&p, "claude-code", &[]).unwrap();
        assert_eq!((a.user_msgs, a.assistant_msgs, a.first_user_internal), (4, 1, false));
        assert_eq!(a.title.as_deref(), Some("The title"));
        assert_eq!(a.first_user.len(), 3);
        let p2 = write(dir.path(), "b.jsonl", &[user("first question\nmore"), assistant("x")]);
        assert_eq!(analyze(&p2, "claude-code", &[]).unwrap().title.as_deref(), Some("first question"));
        let p4 = write(dir.path(), "d.jsonl", &[user("first question"), json!({"type": "ai-title", "aiTitle": "A generated title"}), assistant("x")]);
        assert_eq!(analyze(&p4, "claude-code", &[]).unwrap().title.as_deref(), Some("A generated title"));
        let p5 = write(dir.path(), "e.jsonl", &[json!({"type": "ai-title", "aiTitle": "generated"}), json!({"type": "custom-title", "customTitle": "chosen"}), user("q"), assistant("x")]);
        assert_eq!(analyze(&p5, "claude-code", &[]).unwrap().title.as_deref(), Some("chosen"));
        let p3 = write(dir.path(), "c.jsonl", &[user("[cache-keepalive] ping"), assistant("pong")]);
        assert!(analyze(&p3, "claude-code", &[]).unwrap().first_user_internal);
    }

    #[test]
    fn analyze_redacts_first_user_and_title() {
        let dir = tempfile::tempdir().unwrap();
        let paths = vec!["/vault/secret".to_string()];
        let p = write(dir.path(), "a.jsonl", &[user("open /vault/secret/file please"), assistant("ok")]);
        let a = analyze(&p, "claude-code", &paths).unwrap();
        assert_eq!(a.first_user, vec!["open [private] please".to_string()]);
        assert_eq!(a.title.as_deref(), Some("open [private] please"));
        let p2 = write(dir.path(), "b.jsonl", &[json!({"type": "custom-title", "customTitle": "about /vault/secret/x"}), user("hello"), assistant("ok")]);
        assert_eq!(analyze(&p2, "claude-code", &paths).unwrap().title.as_deref(), Some("about [private]"));
        assert_eq!(analyze(&p, "claude-code", &[]).unwrap().first_user, vec!["open /vault/secret/file please".to_string()]);
    }

    #[test]
    fn read_batch_stops_at_a_partial_line_and_resumes_from_the_offset() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.jsonl");
        let full = format!("{}\n{}\n", user("one"), user("two"));
        std::fs::write(&p, format!("{full}{{\"type\":\"user\"")).unwrap();
        let b = read_batch(&p, "claude-code", 0, 100).unwrap();
        assert_eq!(b.events.len(), 2);
        assert_eq!(b.end, full.len() as u64);
        let again = read_batch(&p, "claude-code", b.end, 100).unwrap();
        assert!(again.events.is_empty());
        assert_eq!(again.end, b.end);
        let limited = read_batch(&p, "claude-code", 0, 1).unwrap();
        assert_eq!(limited.events.len(), 1);
        std::fs::write(&p, format!("{}\n", user("short"))).unwrap();
        assert_eq!(read_batch(&p, "claude-code", 9999, 10).unwrap().events.len(), 1);
    }

    fn row(engine: &str) -> TranscriptRow {
        TranscriptRow { id: 7, engine: engine.into(), session_id: "s".into(), agent_id: String::new(), parent_id: None, path: String::new(), start_cwd: None, origin: "terminal".into(), state: "linked".into(), cull_reason: None, topic_id: Some(1), thread_id: Some(1), started: 100, ended: None, title: None, user_msgs: 0, bytes: 0, first_user: None, imported_offset: 0, scanned: 0 }
    }

    #[test]
    fn imported_events_map_kinds_clip_and_name_uuids() {
        let call = EngineEvent { uuid: Some("u".into()), ts: Some(5), kind: EngineEventKind::ToolCall { id: "c".into(), name: "Bash".into(), input: json!({"command": "x".repeat(5000)}) } };
        let ev = imported_event(&call, &row("claude-code"), 0, 0, &[]).unwrap();
        let (kind, role, body, uuid, ts) = (ev.kind, ev.role, ev.body, ev.uuid, ev.ts);
        assert_eq!((kind, role, uuid.as_str(), ts), ("tool_call", "assistant", "u", 5));
        assert!(body["input"].as_str().unwrap().len() < 2100);
        let small = EngineEvent { uuid: Some("u".into()), ts: None, kind: EngineEventKind::ToolCall { id: "c".into(), name: "Bash".into(), input: json!({"command": "ls"}) } };
        let ev = imported_event(&small, &row("claude-code"), 0, 0, &[]).unwrap();
        let (body, ts) = (ev.body, ev.ts);
        assert_eq!((body["input"]["command"].as_str(), ts), (Some("ls"), 100));
        let result = EngineEvent { uuid: Some("r".into()), ts: None, kind: EngineEventKind::ToolResult { tool_use_id: "c".into(), content: "y".repeat(5000), is_error: true } };
        let ev = imported_event(&result, &row("pi"), 0, 0, &[]).unwrap();
        let (kind, role, body, uuid) = (ev.kind, ev.role, ev.body, ev.uuid);
        assert_eq!((kind, role, uuid.as_str(), body["is_error"].as_bool()), ("tool_result", "tool", "pi:s:r", Some(true)));
        assert!(body["content"].as_str().unwrap().len() < 2100);
        let bare = EngineEvent { uuid: None, ts: None, kind: EngineEventKind::UserText { text: "t".into() } };
        assert_eq!(imported_event(&bare, &row("codex"), 42, 1, &[]).unwrap().uuid, "imp:7:42:1");
        let usage = EngineEvent { uuid: None, ts: None, kind: EngineEventKind::Usage { model: "m".into(), input: 1, cache_write: 0, cache_read: 0, output: 1, message_id: "x".into() } };
        assert!(imported_event(&usage, &row("pi"), 0, 0, &[]).is_none());
        assert!(imported_event(&EngineEvent { uuid: None, ts: None, kind: EngineEventKind::Unknown { kind: "k".into() } }, &row("pi"), 0, 0, &[]).is_none());
        let secret = vec!["/vault/x".to_string()];
        let leaky = EngineEvent { uuid: Some("l".into()), ts: None, kind: EngineEventKind::ToolResult { tool_use_id: "c".into(), content: "see /vault/x/a".into(), is_error: false } };
        let ev = imported_event(&leaky, &row("claude-code"), 0, 0, &secret).unwrap();
        assert_eq!((ev.body["content"].as_str(), ev.redacted), (Some("[private]"), true));
    }

    #[test]
    fn discover_reads_ids_cwds_and_subagents_of_all_three_engines() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = crate::config::Config::for_dir(dir.path());
        cfg.codex_sessions_dirs = vec![dir.path().join("cx/live"), dir.path().join("cx/old")];
        write(&cfg.claude_projects_dir.join("-p"), "sess1.jsonl", &[json!({"type": "user", "cwd": "/w/a", "timestamp": "2026-11-30T10:00:00.000Z", "message": {"content": "x"}})]);
        write(&cfg.claude_projects_dir.join("-p/sess1/subagents"), "agent-z9.jsonl", &[json!({"type": "user", "cwd": "/w/a", "message": {"content": "sub"}})]);
        write(&cfg.claude_projects_dir.join("-p/sess1/subagents"), "agent-z9.meta.json", &[json!({"finished": true})]);
        write(&cfg.pi_sessions_dir.join("--w-a--"), "2026-11-30T10-00-00-000Z_piid.jsonl", &[json!({"type": "session", "id": "piid", "cwd": "/w/a", "timestamp": "2026-11-30T10:00:00.000Z"})]);
        write(&cfg.codex_sessions_dirs[0].join("2026/11/30"), "rollout-x.jsonl", &[json!({"type": "session_meta", "payload": {"id": "cxid", "cwd": "/w/b", "timestamp": "2026-11-30T10:00:00.000Z"}})]);
        write(&cfg.codex_sessions_dirs[1], "rollout-y.jsonl", &[json!({"type": "event_msg"})]);
        let found = discover(&cfg);
        let key = |f: &Found| (f.engine, f.session_id.clone(), f.agent_id.clone(), f.start_cwd.clone());
        let mut keys: Vec<_> = found.iter().map(key).collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                ("claude-code", "sess1".to_string(), String::new(), Some("/w/a".to_string())),
                ("claude-code", "sess1".to_string(), "z9".to_string(), Some("/w/a".to_string())),
                ("codex", "cxid".to_string(), String::new(), Some("/w/b".to_string())),
                ("codex", "rollout-y".to_string(), String::new(), None),
                ("pi", "piid".to_string(), String::new(), Some("/w/a".to_string())),
            ]
        );
        let main = found.iter().find(|f| f.session_id == "sess1" && f.agent_id.is_empty()).unwrap();
        assert_eq!(main.started, 1_796_032_800_000);
        assert!(main.size > 0 && main.mtime > 0);
    }

    #[test]
    fn discover_skips_codex_and_pi_copies_written_by_the_resume_tool() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = crate::config::Config::for_dir(dir.path());
        cfg.codex_sessions_dirs = vec![dir.path().join("cx")];
        let origin = json!({"outil": "claude-code", "id": "c1", "generation": 0});
        write(&cfg.codex_sessions_dirs[0], "rollout-copy.jsonl", &[json!({"type": "session_meta", "payload": {"id": "cxcopy", "cwd": "/w/b", "originator": "keepers-reprise", "keepersReprise": origin}})]);
        write(&cfg.codex_sessions_dirs[0], "rollout-real.jsonl", &[json!({"type": "session_meta", "payload": {"id": "cxreal", "cwd": "/w/b", "originator": "codex_cli_rs"}})]);
        write(&cfg.pi_sessions_dir.join("--w-b--"), "2026-11-30T10-00-00-000Z_picopy.jsonl", &[json!({"type": "session", "id": "picopy", "cwd": "/w/b", "keepersReprise": origin})]);
        write(&cfg.pi_sessions_dir.join("--w-b--"), "2026-11-30T10-00-00-000Z_pireal.jsonl", &[json!({"type": "session", "id": "pireal", "cwd": "/w/b"})]);
        let mut ids: Vec<_> = discover(&cfg).iter().map(|f| (f.engine, f.session_id.clone())).collect();
        ids.sort();
        assert_eq!(ids, vec![("codex", "cxreal".to_string()), ("pi", "pireal".to_string())]);
    }

    #[test]
    fn missing_roots_discover_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(discover(&crate::config::Config::for_dir(dir.path())).is_empty());
    }
}
