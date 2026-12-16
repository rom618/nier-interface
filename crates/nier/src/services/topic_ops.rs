use crate::AppState;
use crate::db::{now_ms, topics as q};
use crate::engine::{EngineKind, profile_of};
use crate::error::{ServiceError, ServiceResult};
use crate::services::{models, workers};
use std::path::Path;

pub const MODES: &[&str] = &["default", "accept edits", "plan", "auto"];
pub const FILE_LIMIT: usize = 50;
const SCAN_LIMIT: usize = 20_000;

pub fn claude_mode(mode: &str) -> &str {
    match mode {
        "accept edits" => "acceptEdits",
        other => other,
    }
}

pub const AUTO_OFF_NOTICE: &str = "Auto mode is off with the external permission judge: this agent runs in Default mode and the judge answers its tool permissions.";

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    None,
    AutoOff,
    Unchecked,
}

pub fn unchecked_notice(label: &str) -> String {
    format!("{label} runs in Auto: nothing checks its commands, neither Nier nor the permission judge.")
}

pub fn guarded_notice(label: &str) -> String {
    format!("{label} runs in Auto: it approves every action itself, and only the guard hook checks them.")
}

pub fn unchecked_text(state: &AppState, engine: &str) -> String {
    let label = engine_label(engine);
    if profile_of(engine).is_some_and(|p| (p.guarded)(&state.config)) { guarded_notice(label) } else { unchecked_notice(label) }
}

pub fn worker_mode<'a>(state: &AppState, topic: &'a q::TopicRow, engine: &str) -> (&'a str, Notice) {
    if !state.engine.has(engine, "permission_modes") {
        return ("auto", Notice::Unchecked);
    }
    if topic.perm_mode == "auto" && state.config.permission_judge == crate::config::PermissionJudge::External {
        return ("default", Notice::AutoOff);
    }
    (claude_mode(&topic.perm_mode), Notice::None)
}

pub async fn set_mode(state: &AppState, thread_id: i64, mode: &str) -> ServiceResult<(String, String)> {
    if !MODES.contains(&mode) {
        return Err(ServiceError::BadRequest(format!("mode must be one of {}", MODES.join(", "))));
    }
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let effective = if state.engine.has(&thread.engine, "permission_modes") { mode } else { "auto" };
    if topic.perm_mode == mode {
        return Ok((mode.to_string(), effective.to_string()));
    }
    if let Some(running) = state.workers.get(thread_id)
        && workers::busy(state, &running).await
    {
        return Err(ServiceError::Conflict("the worker is busy; change the mode when it is idle".into()));
    }
    q::set_perm_mode(&state.pool, topic.id, mode, now_ms()).await?;
    for t in q::threads_of_topic(&state.pool, topic.id).await? {
        if state.engine.has(&t.engine, "permission_modes") {
            workers::restart_resume(state, t.id).await?;
        }
    }
    Ok((mode.to_string(), effective.to_string()))
}

pub async fn move_thread(state: &AppState, thread_id: i64, to_topic: i64, actor: &str, dry_run: bool) -> ServiceResult<crate::services::topic_change::ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    crate::services::topic_change::apply(state, thread.topic_id, crate::services::topic_change::Change::MoveThread { thread_id, to_topic }, actor, None, dry_run).await
}

pub async fn rename_thread(state: &AppState, thread_id: i64, title: &str, actor: &str, dry_run: bool) -> ServiceResult<crate::services::topic_change::ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    crate::services::topic_change::apply(state, thread.topic_id, crate::services::topic_change::Change::RenameThread { thread_id, title: title.to_string() }, actor, None, dry_run).await
}

pub async fn archive_thread(state: &AppState, thread_id: i64, archived: bool, actor: &str, dry_run: bool) -> ServiceResult<crate::services::topic_change::ChangeOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    crate::services::topic_change::apply(state, thread.topic_id, crate::services::topic_change::Change::ArchiveThread { thread_id, archived }, actor, None, dry_run).await
}

pub const EFFORTS: &[&str] = crate::engine::profile::CLAUDE_EFFORTS;
pub const MODEL_ALIASES: &[&str] = &["opus", "sonnet", "haiku", "fable"];

#[derive(Debug, PartialEq, serde::Serialize, utoipa::ToSchema)]
pub struct ModelOut {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub applies: String,
}

pub fn valid_model(model: &str) -> bool {
    let base = model.strip_suffix("[1m]").unwrap_or(model);
    if MODEL_ALIASES.contains(&base) {
        return true;
    }
    base.strip_prefix("claude-").is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
}

pub fn efforts_of(engine: &str) -> &'static [&'static str] {
    profile_of(engine).map_or(&[], |p| p.efforts)
}

pub fn is_engine(id: &str) -> bool {
    EngineKind::parse(id).is_some()
}

pub fn engine_ids() -> Vec<&'static str> {
    EngineKind::ALL.iter().map(|k| k.id()).collect()
}

pub fn effective_model(state: &AppState, thread: &q::ThreadRow) -> Option<String> {
    thread.model.clone().or_else(|| profile_of(&thread.engine).and_then(|p| (p.default_model)(&state.config)))
}

pub fn effective_effort(state: &AppState, thread: &q::ThreadRow) -> Option<String> {
    thread.effort.clone().or_else(|| Some(state.config.default_effort.clone()).filter(|e| profile_of(&thread.engine).is_some_and(|p| p.config_effort) && !e.is_empty()))
}

pub async fn set_model_effort(state: &AppState, thread_id: i64, model: Option<Option<String>>, effort: Option<Option<String>>) -> ServiceResult<ModelOut> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if let Some(Some(m)) = &model {
        if profile_of(&thread.engine).is_some_and(|p| p.free_model_ids) {
            if !valid_model(m) {
                return Err(ServiceError::BadRequest(format!("model must be one of {} (optionally with [1m]) or a full id like claude-opus-4-7", MODEL_ALIASES.join(", "))));
            }
        } else if !models::list(state, &thread.engine, false).await.map_err(ServiceError::Internal)?.iter().any(|c| &c.id == m) {
            return Err(ServiceError::BadRequest(format!("model {m} is not in the {} model list", engine_label(&thread.engine))));
        }
    }
    if let Some(Some(e)) = &effort
        && !efforts_of(&thread.engine).contains(&e.as_str())
    {
        return Err(ServiceError::BadRequest(format!("effort must be one of {}", efforts_of(&thread.engine).join(", "))));
    }
    if matches!(model, Some(Some(_))) && !state.engine.has(&thread.engine, "models") {
        return Err(ServiceError::Conflict(format!("{} takes no model from Nier", engine_label(&thread.engine))));
    }
    if matches!(effort, Some(Some(_))) && !state.engine.has(&thread.engine, "effort") {
        return Err(ServiceError::Conflict(format!("{} takes no effort from Nier", engine_label(&thread.engine))));
    }
    let new_model = model.unwrap_or_else(|| thread.model.clone());
    let new_effort = effort.unwrap_or_else(|| thread.effort.clone());
    let mut applies = "next_start";
    if new_model != thread.model || new_effort != thread.effort {
        q::set_thread_model(&state.pool, thread_id, new_model.as_deref()).await?;
        q::set_thread_effort(&state.pool, thread_id, new_effort.as_deref()).await?;
        match workers::restart_resume(state, thread_id).await? {
            workers::Restart::AfterTurn => applies = "after_turn",
            workers::Restart::Now => applies = "now",
            workers::Restart::NoWorker | workers::Restart::NextStart => {}
        }
    }
    Ok(ModelOut { model: new_model, effort: new_effort, applies: applies.into() })
}

#[derive(Debug, PartialEq, serde::Serialize, utoipa::ToSchema)]
pub struct EngineOut {
    pub engine: String,
    pub applies: String,
    pub auto: bool,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
pub struct DefaultEngineOut {
    pub default_engine: String,
}

pub async fn set_default_engine(state: &AppState, topic_id: i64, engine: &str) -> ServiceResult<DefaultEngineOut> {
    if !is_engine(engine) {
        return Err(ServiceError::BadRequest(format!("unknown engine {engine}")));
    }
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    if topic.kind == "chat" {
        return Err(ServiceError::Conflict("the Chat topic keeps its engine".into()));
    }
    if topic.default_engine != engine {
        q::set_topic_default_engine(&state.pool, topic_id, engine, now_ms()).await?;
        state.bus.send(crate::services::stream::StreamMsg::Topics);
    }
    Ok(DefaultEngineOut { default_engine: engine.to_string() })
}

pub fn engine_label(name: &str) -> &'static str {
    profile_of(name).map_or("unknown engine", |p| p.label)
}

pub async fn set_engine(state: &AppState, thread_id: i64, engine: &str) -> ServiceResult<EngineOut> {
    if !is_engine(engine) {
        return Err(ServiceError::BadRequest(format!("engine must be one of {}", engine_ids().join(", "))));
    }
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if thread.state == "done" {
        return Err(ServiceError::Conflict("thread is done".into()));
    }
    let auto = !state.engine.has(engine, "permission_modes");
    if thread.engine == engine {
        return Ok(EngineOut { engine: engine.to_string(), applies: "next_start".into(), auto });
    }
    let mut session = None;
    let applies = match state.workers.get(thread_id) {
        Some(running) => {
            let working = state.lanes.busy(thread_id) || workers::busy(state, &running).await || crate::db::pending::count_open_for_thread(&state.pool, thread_id).await? > 0;
            if working {
                return Err(ServiceError::Conflict("the agent is working; change the engine when it is idle".into()));
            }
            session = running.status.lock().unwrap().session_id.clone();
            workers::swap_to(state, &running, Some(engine)).await.map_err(|e| match e {
                workers::SwapError::Failed(e) => e,
                refused => ServiceError::Conflict(format!("{refused}; the engine is not changed")),
            })?;
            "now"
        }
        None => {
            q::set_thread_engine(&state.pool, thread_id, engine, now_ms()).await?;
            "next_start"
        }
    };
    let text = format!("Engine changed: {} \u{2192} {}, resumed from a summary", engine_label(&thread.engine), engine_label(engine));
    let body = serde_json::json!({"kind": "engine", "text": text, "from": thread.engine, "to": engine, "session_id": session});
    crate::services::conversation::append(state, crate::services::conversation::Append { thread_id, kind: "marker", role: "system", body, internal: false, source_uuid: None, ts: None }).await?;
    Ok(EngineOut { engine: engine.to_string(), applies: applies.into(), auto })
}

#[derive(Debug, PartialEq, serde::Serialize, utoipa::ToSchema)]
pub struct EngineView {
    pub name: String,
    pub label: String,
    pub capabilities: Vec<String>,
    pub models: Vec<models::ModelChoice>,
    pub efforts: Vec<String>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
    pub models_error: Option<String>,
}

pub async fn engines(state: &AppState, refresh: bool) -> Vec<EngineView> {
    let mut out = Vec::new();
    for profile in crate::engine::profile::profiles() {
        let name = profile.id;
        let (models, models_error) = if state.engine.has(name, "models") {
            match models::list(state, name, refresh).await {
                Ok(list) => (list, None),
                Err(e) => (Vec::new(), Some(e)),
            }
        } else {
            (Vec::new(), None)
        };
        let efforts = if state.engine.has(name, "effort") { efforts_of(name).iter().map(|e| e.to_string()).collect() } else { Vec::new() };
        let (default_model, default_effort) = ((profile.default_model)(&state.config), (profile.default_effort)(&state.config));
        out.push(EngineView { name: name.to_string(), label: engine_label(name).into(), capabilities: state.engine.capabilities(name).iter().map(|c| c.to_string()).collect(), models, efforts, default_model, default_effort, models_error });
    }
    out
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 6 || out.len() >= SCAN_LIMIT {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "dist" | "__pycache__") {
            continue;
        }
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(root, &path, depth + 1, out);
        } else if ft.is_file() && let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_string_lossy().to_string());
        }
    }
}

async fn all_files(folder: &Path) -> Vec<String> {
    let git = tokio::process::Command::new("git").arg("-C").arg(folder).args(["ls-files", "-co", "--exclude-standard"]).output().await;
    if let Ok(o) = git
        && o.status.success()
    {
        return String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.is_empty()).map(str::to_string).take(SCAN_LIMIT).collect();
    }
    let mut out = Vec::new();
    walk(folder, folder, 0, &mut out);
    out
}

pub fn rank(files: Vec<String>, q: &str) -> Vec<String> {
    let needle = q.to_lowercase();
    let mut hits: Vec<(u8, usize, String)> = files
        .into_iter()
        .filter_map(|f| {
            let lower = f.to_lowercase();
            if !needle.is_empty() && !lower.contains(&needle) {
                return None;
            }
            let base = lower.rsplit('/').next().unwrap_or("");
            let tier = if needle.is_empty() || base.starts_with(&needle) { 0 } else if base.contains(&needle) { 1 } else { 2 };
            Some((tier, f.len(), f))
        })
        .collect();
    hits.sort();
    hits.into_iter().take(FILE_LIMIT).map(|h| h.2).collect()
}

pub async fn files(state: &AppState, topic_id: i64, query: &str) -> ServiceResult<Vec<String>> {
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let folder = crate::services::topic_files::folder_of(&state.config, &topic);
    if !folder.is_dir() {
        return Ok(Vec::new());
    }
    Ok(rank(all_files(&folder).await, query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_tables_pin_old_outputs() {
        let names = ["claude-code", "pi", "codex", "agy", "unknown"];
        let labels: Vec<&str> = names.iter().map(|n| engine_label(n)).collect();
        assert_eq!(labels, ["Claude Code", "pi", "Codex", "Antigravity", "unknown engine"]);
        let efforts: Vec<usize> = names.iter().map(|n| efforts_of(n).len()).collect();
        assert_eq!(efforts, [5, 7, 6, 4, 0]);
        assert_eq!(efforts_of("pi")[0], "off");
        assert_eq!(efforts_of("codex")[5], "ultra");
        let known: Vec<bool> = names.iter().map(|n| is_engine(n)).collect();
        assert_eq!(known, [true, true, true, true, false]);
        assert_eq!(engine_ids(), ["claude-code", "pi", "codex", "agy"]);
    }

    #[test]
    fn engine_defaults_pin_old_outputs() {
        let mut cfg = crate::config::Config::for_dir(std::path::Path::new("/tmp/x"));
        cfg.default_model = "opus".into();
        cfg.default_effort = "medium".into();
        cfg.pi_model = Some("p/m".into());
        cfg.codex_model = None;
        cfg.agy_model = Some("g".into());
        let get = |id: &str| profile_of(id).map(|p| ((p.default_model)(&cfg), (p.default_effort)(&cfg)));
        assert_eq!(get("claude-code"), Some((Some("opus".into()), Some("medium".into()))));
        assert_eq!(get("pi"), Some((Some("p/m".into()), None)));
        assert_eq!(get("codex"), Some((None, None)));
        assert_eq!(get("agy"), Some((Some("g".into()), Some("high".into()))));
        assert_eq!(get("unknown"), None);
        cfg.default_effort = String::new();
        assert_eq!((profile_of("claude-code").unwrap().default_effort)(&cfg), None);
        assert!(!(profile_of("agy").unwrap().guarded)(&cfg));
        cfg.agy_guard = Some("g".into());
        assert!((profile_of("agy").unwrap().guarded)(&cfg));
        assert!(!(profile_of("pi").unwrap().guarded)(&cfg));
    }

    #[test]
    fn ranking_prefers_basename_prefix_then_shorter_and_limits() {
        let files = vec!["docs/readme.md".to_string(), "src/main.rs".into(), "README.md".into(), "notes/about-readme.txt".into(), "x.rs".into()];
        assert_eq!(rank(files.clone(), "readme"), vec!["README.md", "docs/readme.md", "notes/about-readme.txt"]);
        assert_eq!(rank(files.clone(), "").len(), 5);
        assert!(rank(files, "zzz").is_empty());
        let many: Vec<String> = (0..200).map(|i| format!("f{i}.txt")).collect();
        assert_eq!(rank(many, "f").len(), FILE_LIMIT);
    }

    #[test]
    fn effort_must_be_one_of_five() {
        assert_eq!(EFFORTS.len(), 5);
        assert!(EFFORTS.contains(&"xhigh"));
        assert!(!EFFORTS.contains(&"ultra"));
    }

    #[test]
    fn model_is_an_alias_or_a_full_id() {
        for ok in ["opus", "sonnet", "haiku", "fable", "opus[1m]", "claude-opus-4-7", "claude-haiku-5-5[1m]"] {
            assert!(valid_model(ok), "{ok}");
        }
        for bad in ["", "gpt-5", "claude-", "claude-Opus", "opus 4", "claude-x;rm", "[1m]"] {
            assert!(!valid_model(bad), "{bad}");
        }
    }

    #[test]
    fn mode_mapping() {
        assert_eq!(claude_mode("accept edits"), "acceptEdits");
        assert_eq!(claude_mode("plan"), "plan");
    }
}
