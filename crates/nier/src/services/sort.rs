use crate::AppState;
use crate::db::sort::{self as q, ProposalRow, RunRow};
use crate::db::topics::{self as topics_q, TopicRow};
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::bootstrap::{latest_handoff, thread_handoff_dir};
use crate::services::topics::{TopicKind, folder_slug};
use crate::services::sort_sessions as sessions;
use crate::services::topic_change::{self, Change, ChangeOut};
use crate::services::workers;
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

pub fn clip(s: &str, max: usize) -> String {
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

pub async fn first_user_messages(state: &AppState, topic: &TopicRow) -> ServiceResult<Vec<String>> {
    Ok(q::first_user_of_topic(&state.pool, topic.id, SESSIONS_PER_FOLDER as i64).await?.iter().map(|m| clip(m, FIRST_MESSAGE_MAX)).collect())
}

pub fn pages_naming(repos: &[PathBuf], topic: &TopicRow, folders: &[PathBuf]) -> Vec<Value> {
    let mut out = Vec::new();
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
            let named = front_value(&content, "folder").map(|f| folders.contains(&expand_home(&f))).unwrap_or(false);
            let mentioned = content.contains(&format!("issues/{}", topic.name)) && topic.name.len() > 3;
            if named || mentioned {
                out.push(json!({"page": p.strip_prefix(repo).unwrap_or(&p).to_string_lossy(), "repo": repo.to_string_lossy(), "name": front_value(&content, "name"), "summary": front_value(&content, "summary"), "folder_field": named}));
            }
        }
    }
    out
}

pub async fn folder_input(state: &AppState, topic: &TopicRow) -> ServiceResult<Value> {
    let folder = PathBuf::from(&topic.folder);
    let mut folders = vec![folder.clone()];
    folders.extend(topics_q::folders_of(&state.pool, topic.id).await?.into_iter().map(|f| PathBuf::from(f.path)));
    let threads = topics_q::threads_of_topic(&state.pool, topic.id).await?;
    let handoff_names: Vec<String> = threads
        .iter()
        .flat_map(|t| std::fs::read_dir(thread_handoff_dir(&folder, t.id)).into_iter().flatten().filter_map(|e| e.ok()).filter_map(move |e| e.file_name().to_str().map(|n| format!("{}/{n}", t.id))))
        .collect();
    let last_handoff = threads.iter().filter_map(|t| latest_handoff(&folder, t.id, None)).max_by_key(|h| h.modified_ms);
    Ok(json!({
        "name": topic.name,
        "folder": topic.folder,
        "kind": topic.kind,
        "state": topic.state,
        "goal": topic.goal,
        "doc_page": topic.doc_page,
        "readme": topic.notes.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(|n| clip(n, README_MAX)).or_else(|| read_clip(&folder.join("README.md"), README_MAX)),
        "handoff": read_clip(&folder.join("HANDOFF.md"), HANDOFF_MAX),
        "handoff_files": handoff_names,
        "last_handoff": last_handoff.map(|h| clip(&h.text, HANDOFF_MAX)),
        "first_user_messages": first_user_messages(state, topic).await?,
        "topic_pages": pages_naming(&state.config.docs_repos, topic, &folders),
    }))
}

pub async fn build_inputs(state: &AppState, dir: &Path, skip_topic: i64, only: Option<&std::collections::HashSet<i64>>) -> ServiceResult<usize> {
    let inputs = dir.join("tmp/inputs");
    std::fs::create_dir_all(&inputs).map_err(|e| ServiceError::Internal(format!("inputs dir: {e}")))?;
    let mut index = Vec::new();
    let mut all = topics_q::list_topics(&state.pool).await?;
    all.retain(|t| t.kind != "chat");
    all.sort_by(|a, b| a.name.cmp(&b.name));
    for topic in all {
        if topic.id == skip_topic || topic.state == "archived" || only.is_some_and(|o| !o.contains(&topic.id)) {
            continue;
        }
        let slug = Some(folder_slug(&topic.name)).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("topic-{}", topic.id));
        let value = folder_input(state, &topic).await?;
        std::fs::write(inputs.join(format!("{slug}.json")), serde_json::to_string_pretty(&value).unwrap_or_default()).map_err(|e| ServiceError::Internal(e.to_string()))?;
        index.push(json!({"name": topic.name, "file": format!("tmp/inputs/{slug}.json"), "kind": topic.kind}));
    }
    std::fs::write(inputs.join("index.json"), serde_json::to_string_pretty(&index).unwrap_or_default()).map_err(|e| ServiceError::Internal(e.to_string()))?;
    Ok(index.len())
}

pub fn prompt(count: usize, scratch: &str, tool_search: bool) -> String {
    let load = if tool_search { " (load it with ToolSearch first)" } else { "" };
    format!(
        "You sort the user's issue folders into Nier topics. Nothing is moved on disk: you only propose.\n\n\
         Read {scratch}/tmp/inputs/index.json ({count} folders), then each file it lists. Each file holds the topic's notes (its former README), HANDOFF, last handoff, the first user messages of its sessions and the docs topic pages that name it.\n\n\
         For every folder decide ONE thing and report it with the tool mcp__nier__signal{load}, verb propose-sort, text = one line giving the reason, data = {{\"folder\": <name from the index>, \"action\": <action>, \"target\": <target>}}.\n\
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
    propose_for(state, None, "full").await
}

pub async fn propose_for(state: &AppState, only: Option<&std::collections::HashSet<i64>>, kind: &str) -> ServiceResult<RunRow> {
    if let Some(running) = q::runs(&state.pool).await?.into_iter().find(|r| r.state == "running") {
        return Err(ServiceError::Conflict(format!("sort run {} is still running", running.id)));
    }
    let name = format!("sort-{}", now_ms());
    let view = crate::services::topics::create(state, &name, TopicKind::Task, None).await?;
    topics_q::set_thread_model(&state.pool, view.threads[0].thread.id, Some(&state.config.sort_model)).await?;
    let scratch = crate::services::topic_files::scratch_dir(&state.config, view.topic.id);
    let count = build_inputs(state, &scratch, view.topic.id, only).await?;
    let run_id = q::insert_run(&state.pool, Some(view.topic.id), count as i64, kind, now_ms()).await?;
    let thread_id = view.threads[0].thread.id;
    if let Err(e) = workers::send_from_app(state, thread_id, &prompt(count, &scratch.to_string_lossy(), state.engine.has(&view.threads[0].thread.engine, "tool_search"))).await {
        q::finish_run(&state.pool, run_id, "failed", now_ms()).await?;
        retire_run_topic(state, view.topic.id).await;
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
    let run = q::run_of_topic(&state.pool, thread.topic_id).await?.filter(|r| r.state == "running" && r.kind != "sessions").ok_or_else(|| ServiceError::BadRequest("propose-sort is only for a running sort run".into()))?;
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
        retire_run_topic(state, thread.topic_id).await;
    }
    Ok(())
}

pub async fn is_run_topic(state: &AppState, topic_id: i64) -> bool {
    matches!(q::run_of_topic(&state.pool, topic_id).await, Ok(Some(_)))
}

pub async fn retire_run_topic(state: &AppState, topic_id: i64) {
    if let Err(e) = crate::services::topics::set_topic_archived(state, topic_id, true).await {
        tracing::warn!("archiving sort run topic {topic_id}: {e}");
    }
}

pub async fn list(state: &AppState, state_filter: Option<&str>) -> ServiceResult<Vec<ProposalView>> {
    let names: std::collections::HashMap<i64, String> = topics_q::list_topics(&state.pool).await?.into_iter().map(|t| (t.id, t.name)).collect();
    Ok(q::list(&state.pool, state_filter).await?.into_iter().map(|p| ProposalView { topic: p.topic_id.and_then(|t| names.get(&t).cloned()).unwrap_or_default(), proposal: p }).collect())
}

pub async fn runs(state: &AppState) -> ServiceResult<Vec<RunRow>> {
    Ok(q::runs(&state.pool).await?)
}

pub async fn resolve_target(state: &AppState, target: Option<&str>) -> ServiceResult<TopicRow> {
    topic_by_folder_name(state, target.unwrap_or("")).await
}

pub async fn apply(state: &AppState, topic: &TopicRow, action: &str, target: Option<&str>, actor: &str, proposal_id: Option<i64>, dry_run: bool) -> ServiceResult<ChangeOut> {
    let change = match action {
        "area" | "task" => Change::Kind(action.into()),
        "archive" => Change::Archive,
        "rename" => Change::Rename(target.unwrap_or("").into()),
        "thread_of" => Change::ThreadOf { area: resolve_target(state, target).await?.id, thread_name: None },
        "merge_into" => Change::MergeInto(resolve_target(state, target).await?.id),
        other => return Err(ServiceError::BadRequest(format!("unknown action {other}"))),
    };
    topic_change::apply(state, topic.id, change, actor, proposal_id, dry_run).await
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AcceptOut {
    pub dry_run: bool,
    pub proposal_id: i64,
    pub state: String,
    pub change: ChangeOut,
}

pub async fn accept_as(state: &AppState, id: i64, edits: Edits, actor: &str, dry_run: bool) -> ServiceResult<AcceptOut> {
    let p = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if p.state != "pending" {
        return Err(ServiceError::Conflict("already decided".into()));
    }
    let action = edits.action.clone().unwrap_or_else(|| p.action.clone());
    let target = edits.target.clone().or(p.target.clone());
    let change = if p.subject == "session_group" {
        sessions::validate_session_action(&action, target.as_deref()).map_err(ServiceError::BadRequest)?;
        sessions::apply_group(state, &p, &action, target.as_deref(), actor, dry_run).await?
    } else {
        validate_action(&action, target.as_deref()).map_err(ServiceError::BadRequest)?;
        let topic = topics_q::get_topic(&state.pool, p.topic_id.ok_or(ServiceError::NotFound)?).await?.ok_or(ServiceError::NotFound)?;
        apply(state, &topic, &action, target.as_deref(), actor, Some(id), dry_run).await?
    };
    if !dry_run {
        q::decide(&state.pool, id, "accepted", &action, target.as_deref(), Some(&change.summary), now_ms()).await?;
    }
    let state_after = if dry_run { "pending" } else { "accepted" };
    Ok(AcceptOut { dry_run, proposal_id: id, state: state_after.into(), change })
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AcceptAllLine {
    pub proposal_id: i64,
    pub action: String,
    pub target: Option<String>,
    pub result: String,
}

pub async fn accept_all(state: &AppState, run_id: Option<i64>, actor: &str, dry_run: bool) -> ServiceResult<Vec<AcceptAllLine>> {
    let mut lines = Vec::new();
    for p in q::pending_of_run(&state.pool, run_id).await? {
        let result = match accept_as(state, p.id, Edits::default(), actor, dry_run).await {
            Ok(out) if dry_run => format!("would apply: {}", out.change.summary),
            Ok(out) => format!("applied: {}", out.change.summary),
            Err(e) => format!("failed: {e}"),
        };
        lines.push(AcceptAllLine { proposal_id: p.id, action: p.action, target: p.target, result });
    }
    Ok(lines)
}

async fn view_of(state: &AppState, id: i64) -> ServiceResult<ProposalView> {
    let mut all = list(state, None).await?;
    all.retain(|v| v.proposal.id == id);
    all.pop().ok_or(ServiceError::NotFound)
}

pub async fn accept(state: &AppState, id: i64, edits: Edits) -> ServiceResult<ProposalView> {
    accept_as(state, id, edits, "rom", false).await?;
    view_of(state, id).await
}

pub async fn refuse_with(state: &AppState, id: i64, reason: Option<&str>, dry_run: bool) -> ServiceResult<ProposalView> {
    let p = q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    if dry_run {
        if p.state != "pending" {
            return Err(ServiceError::Conflict("already decided".into()));
        }
        return view_of(state, id).await;
    }
    if !q::decide(&state.pool, id, "refused", &p.action, p.target.as_deref(), reason, now_ms()).await? {
        return Err(ServiceError::Conflict("already decided".into()));
    }
    view_of(state, id).await
}

pub async fn refuse(state: &AppState, id: i64) -> ServiceResult<ProposalView> {
    refuse_with(state, id, None, false).await
}

pub async fn input_count(state: &AppState) -> ServiceResult<usize> {
    Ok(topics_q::list_topics(&state.pool).await?.iter().filter(|t| t.state != "archived" && t.kind != "chat").count())
}

pub async fn list_filtered(state: &AppState, state_filter: Option<&str>, run: Option<i64>) -> ServiceResult<Vec<ProposalView>> {
    let mut all = list(state, state_filter).await?;
    if let Some(run) = run {
        all.retain(|v| v.proposal.run_id == run);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_normalize_and_near_duplicates_pair_newer_with_older() {
        assert_eq!(normalized_name("Ciel_fix-2"), "ciel-fix");
        assert_eq!(normalized_name("notes-v3"), "notes");
        assert_eq!(normalized_name("dotfiles-old"), "dotfiles");
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("same", "same"), 0);
        let topics = vec![(1, "aether-jekyll".to_string(), 100), (2, "aether-jekyl".to_string(), 200), (3, "ciel".to_string(), 50), (4, "ciel2".to_string(), 60), (5, "xyz".to_string(), 1), (6, "xyz1".to_string(), 2), (7, "unrelated-thing".to_string(), 5)];
        let pairs = near_duplicates(&topics);
        assert_eq!(pairs, vec![(2, 1, "aether-jekyll".to_string()), (4, 3, "ciel".to_string())]);
    }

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
        let p = prompt(3, "/s/1", true);
        for a in ACTIONS {
            assert!(p.contains(a));
        }
        assert!(p.contains("propose-sort") && p.contains("3 folders"));
    }

    #[test]
    fn tool_search_is_named_only_when_the_engine_has_it() {
        assert!(prompt(3, "/s/1", true).contains("mcp__nier__signal (load it with ToolSearch first), verb propose-sort"));
        let without = prompt(3, "/s/1", false);
        assert!(!without.contains("ToolSearch") && without.contains("mcp__nier__signal, verb propose-sort"));
    }
}

pub const STALE_DONE_DAYS: i64 = 60;
pub const WEEK_MS: i64 = 7 * 24 * 3600 * 1000;

pub fn normalized_name(name: &str) -> String {
    let mut n = name.to_lowercase().replace('_', "-");
    loop {
        let before = n.clone();
        for suffix in ["-old", "-new", "-copy", "-wip", "-tmp", "-backup"] {
            if let Some(s) = n.strip_suffix(suffix) {
                n = s.to_string();
            }
        }
        let digits = n.trim_end_matches(|c: char| c.is_ascii_digit());
        if digits.len() < n.len() {
            let t = digits.trim_end_matches(['-', 'v']);
            n = t.to_string();
        }
        if n == before {
            return n.trim_matches('-').to_string();
        }
    }
}

pub fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

pub fn names_close(a: &str, b: &str) -> bool {
    let (na, nb) = (normalized_name(a), normalized_name(b));
    if na.len() < 4 || nb.len() < 4 {
        return false;
    }
    na == nb || (na.len() >= 7 && nb.len() >= 7 && edit_distance(&na, &nb) <= 1)
}

pub fn near_duplicates(topics: &[(i64, String, i64)]) -> Vec<(i64, i64, String)> {
    let mut out = Vec::new();
    for (i, (id_a, name_a, created_a)) in topics.iter().enumerate() {
        for (id_b, name_b, created_b) in &topics[i + 1..] {
            if !names_close(name_a, name_b) {
                continue;
            }
            let (newer, older, older_name) = if created_a >= created_b { (*id_a, *id_b, name_b) } else { (*id_b, *id_a, name_a) };
            out.push((newer, older, older_name.clone()));
        }
    }
    out
}

#[derive(Debug, Default, PartialEq, Serialize, ToSchema)]
pub struct WeeklyReport {
    pub run_id: Option<i64>,
    pub archive: usize,
    pub merges: usize,
    pub new_folders: usize,
    pub worker_run: Option<i64>,
}

pub async fn weekly(state: &AppState, now: i64) -> ServiceResult<WeeklyReport> {
    let mut report = WeeklyReport::default();
    let topics: Vec<TopicRow> = topics_q::list_topics(&state.pool).await?.into_iter().filter(|t| t.state != "archived" && t.kind != "chat" && !t.name.starts_with("sort-")).collect();
    let run_id = q::insert_run(&state.pool, None, topics.len() as i64, "weekly", now).await?;
    report.run_id = Some(run_id);
    for t in &topics {
        let stale = t.state == "done" && now - t.updated >= STALE_DONE_DAYS * 86_400_000;
        if stale && !q::has_proposal(&state.pool, t.id, "archive", None).await? {
            let days = (now - t.updated) / 86_400_000;
            q::upsert_proposal(&state.pool, run_id, t.id, "archive", None, &format!("done for {days} days"), now).await?;
            report.archive += 1;
        }
    }
    let named: Vec<(i64, String, i64)> = topics.iter().map(|t| (t.id, t.name.clone(), t.created)).collect();
    for (newer, _older, older_name) in near_duplicates(&named) {
        if !q::has_proposal(&state.pool, newer, "merge_into", Some(&older_name)).await? && !q::has_proposal(&state.pool, newer, "archive", None).await? {
            q::upsert_proposal(&state.pool, run_id, newer, "merge_into", Some(&older_name), &format!("name nearly equals {older_name}"), now).await?;
            report.merges += 1;
        }
    }
    q::finish_run(&state.pool, run_id, "done", now).await?;
    let threshold = q::last_accepted_ms(&state.pool).await?;
    let sorted: std::collections::HashSet<i64> = q::topics_with_proposals(&state.pool).await?.into_iter().collect();
    let fresh: std::collections::HashSet<i64> = topics.iter().filter(|t| t.created > threshold && !sorted.contains(&t.id)).map(|t| t.id).collect();
    report.new_folders = fresh.len();
    if !fresh.is_empty() {
        let run = propose_for(state, Some(&fresh), "weekly-new").await?;
        report.worker_run = Some(run.id);
    }
    Ok(report)
}

pub async fn weekly_due(state: &AppState, now: i64) -> ServiceResult<bool> {
    Ok(q::last_run_of_kind(&state.pool, "weekly").await?.is_none_or(|r| now - r.created >= WEEK_MS))
}

pub fn spawn_weekly(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let now = now_ms();
            if weekly_due(&state, now).await.unwrap_or(false)
                && let Err(e) = weekly(&state, now).await
            {
                tracing::warn!(error = %e, "weekly sort failed");
            }
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    })
}
