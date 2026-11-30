use crate::AppState;
use crate::db::items::NewItem;
use crate::db::sort::{self as q, ProposalRow, RunRow};
use crate::db::topics::{self as topics_q, TopicRow};
use crate::db::now_ms;
use crate::engine::EngineEventKind;
use crate::engine::claude_code::transcript::{Parser, project_dir};
use crate::error::{ServiceError, ServiceResult};
use crate::services::bootstrap::latest_handoff;
use crate::services::topics::{TopicKind, folder_slug, valid_name};
use crate::services::{items, workers};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use utoipa::ToSchema;

pub const ACTIONS: &[&str] = &["area", "thread_of", "task", "archive", "merge_into", "rename"];
const README_MAX: usize = 1500;
const HANDOFF_MAX: usize = 1500;
const FIRST_MESSAGE_MAX: usize = 300;
const SESSIONS_PER_FOLDER: usize = 3;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ProposalView {
    #[serde(flatten)]
    pub proposal: ProposalRow,
    pub topic: String,
}

#[derive(Clone, Debug, Deserialize, ToSchema, Default)]
pub struct Edits {
    pub action: Option<String>,
    pub target: Option<String>,
}

fn clip(s: &str, max: usize) -> String {
    let cut: String = s.chars().take(max).collect();
    if s.chars().count() > max { format!("{cut}...") } else { cut }
}

fn read_clip(path: &Path, max: usize) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let t = text.trim();
    (!t.is_empty()).then(|| clip(t, max))
}

fn front_value(content: &str, key: &str) -> Option<String> {
    let mut lines = content.lines();
    if lines.next() != Some("---") {
        return None;
    }
    lines.take_while(|l| *l != "---").find_map(|l| l.strip_prefix(&format!("{key}:")).map(|v| v.trim().to_string()))
}

fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(path),
    }
}

pub fn first_user_messages(projects_dir: &Path, folder: &Path) -> Vec<String> {
    let dir = project_dir(projects_dir, folder);
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = Vec::new();
    for (_, path) in files.into_iter().take(SESSIONS_PER_FOLDER) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let mut parser = Parser::new();
        'file: for line in text.lines() {
            for e in parser.parse_line(line) {
                if let EngineEventKind::UserText { text } = e.kind
                    && !text.starts_with(crate::engine::INTERNAL_MARKER)
                {
                    out.push(clip(&text, FIRST_MESSAGE_MAX));
                    break 'file;
                }
            }
        }
    }
    out
}

pub fn pages_naming(repos: &[PathBuf], topic: &TopicRow) -> Vec<Value> {
    let mut out = Vec::new();
    let folder = PathBuf::from(&topic.folder);
    for repo in repos {
        let Ok(rd) = std::fs::read_dir(repo.join("topics")) else { continue };
        let mut files = Vec::new();
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_file() && p.extension().is_some_and(|x| x == "md") {
                files.push(p);
            } else if p.join("index.md").is_file() {
                files.push(p.join("index.md"));
            }
        }
        files.sort();
        for p in files {
            let Ok(content) = std::fs::read_to_string(&p) else { continue };
            let named = front_value(&content, "folder").map(|f| expand_home(&f) == folder).unwrap_or(false);
            let mentioned = content.contains(&format!("issues/{}", topic.name)) && topic.name.len() > 3;
            if named || mentioned {
                out.push(json!({"page": p.strip_prefix(repo).unwrap_or(&p).to_string_lossy(), "repo": repo.to_string_lossy(), "name": front_value(&content, "name"), "summary": front_value(&content, "summary"), "folder_field": named}));
            }
        }
    }
    out
}

pub fn folder_input(state: &AppState, topic: &TopicRow) -> Value {
    let folder = PathBuf::from(&topic.folder);
    let handoff_names: Vec<String> = std::fs::read_dir(folder.join("handoffs")).map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str().map(str::to_string)).collect()).unwrap_or_default();
    json!({
        "name": topic.name,
        "folder": topic.folder,
        "kind": topic.kind,
        "state": topic.state,
        "readme": read_clip(&folder.join("README.md"), README_MAX),
        "handoff": read_clip(&folder.join("HANDOFF.md"), HANDOFF_MAX),
        "handoff_files": handoff_names,
        "last_handoff": latest_handoff(&folder).map(|h| clip(&h.text, HANDOFF_MAX)),
        "first_user_messages": first_user_messages(&state.config.claude_projects_dir, &folder),
        "topic_pages": pages_naming(&state.config.docs_repos, topic),
    })
}

pub async fn build_inputs(state: &AppState, dir: &Path, skip_topic: i64) -> ServiceResult<usize> {
    let inputs = dir.join("inputs");
    std::fs::create_dir_all(&inputs).map_err(|e| ServiceError::Internal(format!("inputs dir: {e}")))?;
    let mut index = Vec::new();
    let mut all = topics_q::list_topics(&state.pool).await?;
    all.sort_by(|a, b| a.name.cmp(&b.name));
    for topic in all {
        if topic.id == skip_topic || topic.state == "archived" {
            continue;
        }
        let slug = folder_slug(&topic.name);
        let value = folder_input(state, &topic);
        std::fs::write(inputs.join(format!("{slug}.json")), serde_json::to_string_pretty(&value).unwrap_or_default()).map_err(|e| ServiceError::Internal(e.to_string()))?;
        index.push(json!({"name": topic.name, "file": format!("inputs/{slug}.json"), "kind": topic.kind}));
    }
    std::fs::write(inputs.join("index.json"), serde_json::to_string_pretty(&index).unwrap_or_default()).map_err(|e| ServiceError::Internal(e.to_string()))?;
    Ok(index.len())
}

pub fn prompt(count: usize) -> String {
    format!(
        "You sort the user's issue folders into Nier topics. Nothing is moved on disk: you only propose.\n\n\
         Read inputs/index.json ({count} folders), then each inputs/<file> it lists. Each file holds the folder's README, HANDOFF, last handoff, the first user messages of its Claude Code sessions and the docs topic pages that name it.\n\n\
         For every folder decide ONE thing and report it with the tool mcp__nier__signal (load it with ToolSearch first), verb propose-sort, text = one line giving the reason, data = {{\"folder\": <name from the index>, \"action\": <action>, \"target\": <target>}}.\n\
         Actions:\n\
         - area: a recurring topic that never ends (dotfiles, a machine, an app); it holds threads.\n\
         - thread_of: a piece of work that belongs inside an existing or proposed area; target = the area's name.\n\
         - task: a one-off job that ends; keep it as it is.\n\
         - archive: finished and not needed again; still searchable.\n\
         - merge_into: the same work as another folder; target = the folder to merge into.\n\
         - rename: the name is misleading; target = the new name (lowercase, hyphens).\n\
         target is required for thread_of, merge_into and rename and omitted otherwise. Call the tool once per folder, never guess when the inputs are empty (use task). When every folder has a proposal, call mcp__nier__signal with verb done and a one-line summary, then reply: finished."
    )
}

pub async fn propose(state: &AppState) -> ServiceResult<RunRow> {
    if let Some(running) = q::runs(&state.pool).await?.into_iter().find(|r| r.state == "running") {
        return Err(ServiceError::Conflict(format!("sort run {} is still running", running.id)));
    }
    let name = format!("sort-{}", now_ms());
    let view = crate::services::topics::create(state, &name, TopicKind::Task, None).await?;
    topics_q::set_model(&state.pool, view.topic.id, &state.config.sort_model).await?;
    let count = build_inputs(state, std::path::Path::new(&view.topic.folder), view.topic.id).await?;
    let run_id = q::insert_run(&state.pool, view.topic.id, count as i64, now_ms()).await?;
    let thread_id = view.threads[0].thread.id;
    if let Err(e) = workers::send_message(state, thread_id, &prompt(count)).await {
        q::finish_run(&state.pool, run_id, "failed", now_ms()).await?;
        return Err(e);
    }
    q::run_of_topic(&state.pool, view.topic.id).await?.ok_or(ServiceError::NotFound)
}

async fn topic_by_folder_name(state: &AppState, name: &str) -> ServiceResult<TopicRow> {
    if let Some(t) = topics_q::get_topic_by_name(&state.pool, name).await? {
        return Ok(t);
    }
    topics_q::list_topics(&state.pool).await?.into_iter().find(|t| Path::new(&t.folder).file_name().is_some_and(|n| n.to_string_lossy() == name)).ok_or_else(|| ServiceError::BadRequest(format!("unknown folder {name}")))
}

pub fn validate_action(action: &str, target: Option<&str>) -> Result<(), String> {
    if !ACTIONS.contains(&action) {
        return Err(format!("action must be one of {}", ACTIONS.join(", ")));
    }
    if matches!(action, "thread_of" | "merge_into" | "rename") && target.is_none_or(|t| t.trim().is_empty()) {
        return Err(format!("data.target is required for {action}"));
    }
    Ok(())
}

pub async fn record_proposal(state: &AppState, worker_thread: i64, text: &str, data: Option<&Value>) -> ServiceResult<Value> {
    let thread = topics_q::get_thread(&state.pool, worker_thread).await?.ok_or(ServiceError::NotFound)?;
    let run = q::run_of_topic(&state.pool, thread.topic_id).await?.filter(|r| r.state == "running").ok_or_else(|| ServiceError::BadRequest("propose-sort is only for a running sort run".into()))?;
    let get = |k: &str| data.and_then(|d| d.get(k)).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let folder = get("folder").ok_or_else(|| ServiceError::BadRequest("data.folder is required".into()))?;
    let action = get("action").ok_or_else(|| ServiceError::BadRequest("data.action is required".into()))?;
    validate_action(action, get("target")).map_err(ServiceError::BadRequest)?;
    let topic = topic_by_folder_name(state, folder).await?;
    if topic.id == thread.topic_id {
        return Err(ServiceError::BadRequest("the scratch topic is not sorted".into()));
    }
    let id = q::upsert_proposal(&state.pool, run.id, topic.id, action, get("target"), text, now_ms()).await?;
    Ok(json!({"shown": true, "proposal_id": id}))
}

pub async fn on_done(state: &AppState, worker_thread: i64) -> ServiceResult<()> {
    let Some(thread) = topics_q::get_thread(&state.pool, worker_thread).await? else { return Ok(()) };
    if let Some(run) = q::run_of_topic(&state.pool, thread.topic_id).await?.filter(|r| r.state == "running") {
        q::finish_run(&state.pool, run.id, "done", now_ms()).await?;
    }
    Ok(())
}

pub async fn list(state: &AppState, state_filter: Option<&str>) -> ServiceResult<Vec<ProposalView>> {
    let names: std::collections::HashMap<i64, String> = topics_q::list_topics(&state.pool).await?.into_iter().map(|t| (t.id, t.name)).collect();
    Ok(q::list(&state.pool, state_filter).await?.into_iter().map(|p| ProposalView { topic: names.get(&p.topic_id).cloned().unwrap_or_default(), proposal: p }).collect())
}

pub async fn runs(state: &AppState) -> ServiceResult<Vec<RunRow>> {
    Ok(q::runs(&state.pool).await?)
}

fn busy(state: &AppState, thread_id: i64) -> bool {
    state.workers.get(thread_id).is_some_and(|r| {
        let s = r.status.lock().unwrap();
        s.working || !s.open_tools.is_empty() || s.stopping
    })
}

async fn quiesce(state: &AppState, topic_id: i64) -> ServiceResult<Vec<i64>> {
    let threads = topics_q::threads_of_topic(&state.pool, topic_id).await?;
    if threads.iter().any(|t| busy(state, t.id)) {
        return Err(ServiceError::Conflict("a worker of that topic is busy; try again when it is idle".into()));
    }
    for t in &threads {
        workers::retire_thread(state, t.id).await;
        if state.workers.get(t.id).is_some() {
            return Err(ServiceError::Conflict("a worker of that topic could not be stopped".into()));
        }
    }
    Ok(threads.iter().map(|t| t.id).collect())
}

async fn follow_up(state: &AppState, topic_id: i64, text: String) -> ServiceResult<()> {
    items::create(state, NewItem { kind: "later".into(), short: items::short_of(&text), text, topic_id: Some(topic_id), allow_other: true, choices_json: Some(r#"[{"id":"done","label":"Done"}]"#.into()), ..Default::default() }).await?;
    Ok(())
}

pub async fn apply(state: &AppState, topic: &TopicRow, action: &str, target: Option<&str>) -> ServiceResult<String> {
    let now = now_ms();
    match action {
        "area" | "task" => {
            topics_q::set_kind(&state.pool, topic.id, action, now).await?;
            Ok(format!("kind set to {action}"))
        }
        "archive" => {
            crate::services::topics::set_topic_archived(state, topic.id, true).await?;
            Ok("archived".into())
        }
        "rename" => {
            let new_name = valid_name(target.unwrap_or(""))?;
            if topics_q::get_topic_by_name(&state.pool, &new_name).await?.is_some() {
                return Err(ServiceError::Conflict("a topic with that name exists".into()));
            }
            topics_q::rename(&state.pool, topic.id, &new_name, now).await?;
            follow_up(state, topic.id, format!("Rename the folder {} to {} by hand (Nier left it where it is).", topic.folder, folder_slug(&new_name))).await?;
            Ok(format!("renamed to {new_name}"))
        }
        "thread_of" => {
            let area = topic_by_folder_name(state, target.unwrap_or("")).await?;
            if area.id == topic.id || area.kind != "area" {
                return Err(ServiceError::BadRequest("the target must be another topic of kind area; accept its area proposal first".into()));
            }
            quiesce(state, topic.id).await?;
            q::move_threads(&state.pool, topic.id, area.id).await?;
            crate::services::topics::set_topic_archived(state, topic.id, true).await?;
            follow_up(state, area.id, format!("Folder {} is now a thread of {}: move or remove it by hand (Nier left it where it is).", topic.folder, area.name)).await?;
            Ok(format!("threads moved under {}", area.name))
        }
        "merge_into" => {
            let into = topic_by_folder_name(state, target.unwrap_or("")).await?;
            if into.id == topic.id {
                return Err(ServiceError::BadRequest("a topic cannot merge into itself".into()));
            }
            quiesce(state, topic.id).await?;
            let into_threads = quiesce(state, into.id).await?;
            let into_thread = *into_threads.iter().min().ok_or(ServiceError::NotFound)?;
            let from_threads: Vec<i64> = topics_q::threads_of_topic(&state.pool, topic.id).await?.into_iter().map(|t| t.id).collect();
            q::merge_threads(&state.pool, &from_threads, into_thread, into.id).await?;
            crate::services::topics::set_topic_archived(state, topic.id, true).await?;
            follow_up(state, into.id, format!("Folder {} was merged into {}: move its files or remove it by hand (Nier left it where it is).", topic.folder, into.name)).await?;
            Ok(format!("conversation merged into {}", into.name))
        }
        other => Err(ServiceError::BadRequest(format!("unknown action {other}"))),
    }
}

pub async fn accept(state: &AppState, id: i64, edits: Edits) -> ServiceResult<ProposalView> {
    let p = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if p.state != "pending" {
        return Err(ServiceError::Conflict("already decided".into()));
    }
    let action = edits.action.clone().unwrap_or_else(|| p.action.clone());
    let target = edits.target.clone().or(p.target.clone());
    validate_action(&action, target.as_deref()).map_err(ServiceError::BadRequest)?;
    let topic = topics_q::get_topic(&state.pool, p.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let note = apply(state, &topic, &action, target.as_deref()).await?;
    q::decide(&state.pool, id, "accepted", &action, target.as_deref(), Some(&note), now_ms()).await?;
    let mut all = list(state, None).await?;
    all.retain(|v| v.proposal.id == id);
    all.pop().ok_or(ServiceError::NotFound)
}

pub async fn refuse(state: &AppState, id: i64) -> ServiceResult<ProposalView> {
    let p = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if !q::decide(&state.pool, id, "refused", &p.action, p.target.as_deref(), None, now_ms()).await? {
        return Err(ServiceError::Conflict("already decided".into()));
    }
    let mut all = list(state, None).await?;
    all.retain(|v| v.proposal.id == id);
    all.pop().ok_or(ServiceError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_validation() {
        assert!(validate_action("area", None).is_ok());
        assert!(validate_action("thread_of", Some("dotfiles")).is_ok());
        assert!(validate_action("thread_of", None).is_err());
        assert!(validate_action("merge_into", Some(" ")).is_err());
        assert!(validate_action("rename", Some("x")).is_ok());
        assert!(validate_action("explode", None).is_err());
    }

    #[test]
    fn front_matter_values() {
        let page = "---\nname: x\nsummary: does things\nfolder: ~/claude/issues/x\n---\nbody";
        assert_eq!(front_value(page, "summary").as_deref(), Some("does things"));
        assert_eq!(front_value(page, "missing"), None);
        assert_eq!(front_value("no front", "name"), None);
    }

    #[test]
    fn prompt_names_the_button_and_every_action() {
        let p = prompt(3);
        for a in ACTIONS {
            assert!(p.contains(a));
        }
        assert!(p.contains("propose-sort") && p.contains("3 folders"));
    }
}
