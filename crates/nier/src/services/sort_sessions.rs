use crate::AppState;
use crate::db::now_ms;
use crate::db::sort::{self as q, ProposalRow, RunRow};
use crate::db::topics as topics_q;
use crate::db::transcripts::{self as tq, TranscriptRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::sort::resolve_target;
use crate::util::text::clip_chars;
use crate::services::topic_change::ChangeOut;
use crate::services::topics::{self, TopicKind};
use crate::services::transcript_change;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use crate::services::ports::WorkerControl;

pub const SESSION_ACTIONS: &[&str] = &["attach_session", "new_topic", "cull"];
pub const NEW_TOPIC_STATES: &[&str] = &["active", "paused"];
const REASON_MAX: usize = 200;
const INPUT_SESSIONS_MAX: usize = 200;

pub fn group_key(cwd: Option<&str>, home: &Path) -> String {
    let Some(cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) else { return "unknown".into() };
    let path = Path::new(cwd);
    if path == home {
        return "home".into();
    }
    if path.starts_with(home.join("claude/scratch")) {
        return "scratch".into();
    }
    for dir in path.ancestors() {
        if dir == home || dir.parent().is_none() {
            break;
        }
        if std::fs::symlink_metadata(dir.join(".git")).is_ok() {
            return dir.to_string_lossy().into_owned();
        }
    }
    cwd.to_string()
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn key_of(cwd: Option<&str>) -> String {
    group_key(cwd, &home_dir())
}

pub struct Group {
    pub key: String,
    pub cwds: Vec<String>,
    pub sessions: Vec<TranscriptRow>,
}

pub async fn groups(state: &AppState) -> ServiceResult<Vec<Group>> {
    let home = home_dir();
    let mut out: Vec<Group> = Vec::new();
    for g in tq::groups_unsorted(&state.pool).await? {
        let rows = tq::unsorted_of_cwd(&state.pool, g.start_cwd.as_deref()).await?;
        if rows.is_empty() {
            continue;
        }
        let key = group_key(g.start_cwd.as_deref(), &home);
        let cwd = g.start_cwd.clone().unwrap_or_default();
        match out.iter_mut().find(|x| x.key == key) {
            Some(x) => {
                if !x.cwds.contains(&cwd) {
                    x.cwds.push(cwd);
                }
                x.sessions.extend(rows);
            }
            None => out.push(Group { key, cwds: vec![cwd], sessions: rows }),
        }
    }
    for g in &mut out {
        g.sessions.sort_by_key(|r| (r.started, r.id));
    }
    Ok(out)
}

pub async fn input_count(state: &AppState) -> ServiceResult<usize> {
    Ok(groups(state).await?.len())
}

fn session_input(r: &TranscriptRow) -> Value {
    let first_user: Vec<String> = r.first_user.as_deref().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    json!({"id": r.id, "engine": r.engine, "started": r.started, "ended": r.ended, "user_msgs": r.user_msgs, "bytes": r.bytes, "title": r.title, "first_user": first_user})
}

pub async fn build_session_inputs(state: &AppState, dir: &Path) -> ServiceResult<usize> {
    let inputs = dir.join("tmp/inputs");
    std::fs::create_dir_all(&inputs).map_err(|e| ServiceError::Internal(format!("inputs dir: {e}")))?;
    let write = |name: &str, v: &Value| std::fs::write(inputs.join(name), serde_json::to_string_pretty(v).unwrap_or_default()).map_err(|e| ServiceError::Internal(e.to_string()));
    let topics: Vec<Value> = topics_q::list_topics(&state.pool)
        .await?
        .into_iter()
        .filter(|t| !t.private && !t.name.starts_with("sort-"))
        .map(|t| json!({"id": t.id, "name": t.name, "kind": t.kind, "state": t.state, "goal": t.goal, "doc_page": t.doc_page}))
        .collect();
    write("topics.json", &Value::Array(topics))?;
    let all = groups(state).await?;
    let mut index = Vec::new();
    for (n, g) in all.iter().enumerate() {
        let file = format!("group-{}.json", n + 1);
        let shown: Vec<Value> = g.sessions.iter().take(INPUT_SESSIONS_MAX).map(session_input).collect();
        write(&file, &json!({"group": g.key, "start_cwds": g.cwds, "session_count": g.sessions.len(), "sessions": shown}))?;
        index.push(json!({"group": g.key, "file": format!("tmp/inputs/{file}"), "sessions": g.sessions.len()}));
    }
    write("index.json", &Value::Array(index))?;
    Ok(all.len())
}

pub fn prompt(count: usize, scratch: &str, tool_search: bool) -> String {
    let load = if tool_search { " (load it with ToolSearch first)" } else { "" };
    format!(
        "You sort the user's unsorted AI sessions into Nier topics. Nothing is moved on disk: you only propose.\n\n\
         Read {scratch}/tmp/inputs/index.json ({count} groups), {scratch}/tmp/inputs/topics.json (every topic: id, name, kind, state, goal, doc_page) and each group file the index lists. A group holds sessions that started in the same git repo, in the home folder (home), in the scratch area (scratch) or in one folder. Each session has an id, engine, start and end time, user message count, size, title and its first user messages.\n\n\
         For every group decide what to do with its sessions and report it with the tool mcp__nier__signal{load}, verb propose-session-sort, text = one line giving the reason, data = {{\"group\": <group from the index>, \"action\": <action>, \"target\": <target>, \"sessions\": [<session ids>]}}.\n\
         Actions:\n\
         - attach_session: the sessions belong to an existing topic; target = that topic's exact name from topics.json. This is how a session joins an area or a task; there is no other placement.\n\
         - new_topic: the sessions are a subject that has no topic yet; target = a new name (lowercase, hyphens, no slash); optional data.state = active or paused (default paused: old work).\n\
         - cull: one-off throwaway work: a quick question tied to no subject, under 5 user messages, no files for the user. text = the reason (it is kept). target is omitted.\n\
         sessions is optional: omit it when the whole group gets one action; list the ids when different sessions of one group go different ways (one call per subset). Every session of a group should end up in exactly one call. Never guess when a group's inputs are thin: prefer attach_session to a clearly matching topic, else new_topic paused. When every group has a proposal, call mcp__nier__signal with verb done and a one-line summary, then reply: finished."
    )
}

pub async fn propose_sessions(state: &AppState) -> ServiceResult<RunRow> {
    if let Some(running) = q::runs(&state.pool).await?.into_iter().find(|r| r.state == "running") {
        return Err(ServiceError::Conflict(format!("sort run {} is still running", running.id)));
    }
    if groups(state).await?.is_empty() {
        return Err(ServiceError::BadRequest("no unsorted sessions to sort; scan transcripts first".into()));
    }
    let name = format!("sort-{}", now_ms());
    let view = topics::create(state, &name, TopicKind::Task, None).await?;
    topics_q::set_thread_model(&state.pool, view.threads[0].thread.id, Some(&state.config.sort_model)).await?;
    let scratch = crate::services::topic_files::scratch_dir(&state.config, view.topic.id);
    let count = build_session_inputs(state, &scratch).await?;
    let run_id = q::insert_run(&state.pool, Some(view.topic.id), count as i64, "sessions", now_ms()).await?;
    let thread_id = view.threads[0].thread.id;
    if let Err(e) = state.send_from_app(thread_id, &prompt(count, &scratch.to_string_lossy(), state.engine.has(&view.threads[0].thread.engine, "tool_search"))).await {
        q::finish_run(&state.pool, run_id, "failed", now_ms()).await?;
        crate::services::sort::retire_run_topic(state, view.topic.id).await;
        return Err(e);
    }
    q::run_of_topic(&state.pool, view.topic.id).await?.ok_or(ServiceError::NotFound)
}

pub fn validate_session_action(action: &str, target: Option<&str>) -> Result<(), String> {
    if !SESSION_ACTIONS.contains(&action) {
        return Err(format!("action must be one of {}", SESSION_ACTIONS.join(", ")));
    }
    if matches!(action, "attach_session" | "new_topic") && target.is_none_or(|t| t.trim().is_empty()) {
        return Err(format!("data.target is required for {action}"));
    }
    Ok(())
}

fn session_ids_of(data: Option<&Value>) -> Result<Option<Vec<i64>>, ServiceError> {
    let Some(v) = data.and_then(|d| d.get("sessions")).filter(|v| !v.is_null()) else { return Ok(None) };
    let arr = v.as_array().ok_or_else(|| ServiceError::BadRequest("data.sessions must be a list of session ids".into()))?;
    let mut ids = Vec::new();
    for x in arr {
        ids.push(x.as_i64().ok_or_else(|| ServiceError::BadRequest("data.sessions must be a list of session ids".into()))?);
    }
    ids.sort_unstable();
    ids.dedup();
    Ok((!ids.is_empty()).then_some(ids))
}

pub async fn record_group_proposal(state: &AppState, worker_thread: i64, text: &str, data: Option<&Value>) -> ServiceResult<Value> {
    let thread = topics_q::get_thread(&state.pool, worker_thread).await?.ok_or(ServiceError::NotFound)?;
    let run = q::run_of_topic(&state.pool, thread.topic_id).await?.filter(|r| r.state == "running" && r.kind == "sessions").ok_or_else(|| ServiceError::BadRequest("propose-session-sort is only for a running session sort run".into()))?;
    let get = |k: &str| data.and_then(|d| d.get(k)).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let group = get("group").ok_or_else(|| ServiceError::BadRequest("data.group is required".into()))?;
    let action = get("action").ok_or_else(|| ServiceError::BadRequest("data.action is required".into()))?;
    let target = get("target");
    validate_session_action(action, target).map_err(ServiceError::BadRequest)?;
    let all = groups(state).await?;
    let g = all.iter().find(|g| g.key == group).ok_or_else(|| ServiceError::BadRequest(format!("unknown group {group}")))?;
    let ids = session_ids_of(data)?;
    if let Some(ids) = &ids
        && let Some(bad) = ids.iter().find(|i| !g.sessions.iter().any(|s| s.id == **i))
    {
        return Err(ServiceError::BadRequest(format!("session {bad} is not an unsorted session of group {group}")));
    }
    let topic_state = get("state");
    if topic_state.is_some_and(|s| !NEW_TOPIC_STATES.contains(&s)) {
        return Err(ServiceError::BadRequest("data.state must be active or paused".into()));
    }
    match action {
        "attach_session" => {
            resolve_target(state, target).await?;
        }
        "new_topic" => {
            let name = topics::valid_name(target.unwrap_or(""))?;
            if topics_q::get_topic_by_name(&state.pool, &name).await?.is_some() {
                return Err(ServiceError::BadRequest(format!("topic {name} already exists; use attach_session")));
            }
        }
        _ => {}
    }
    let ids_json = ids.as_ref().map(|i| serde_json::to_string(i).unwrap_or_default());
    let stored_target = if action == "cull" { None } else { target };
    let stored_state = (action == "new_topic").then_some(topic_state.unwrap_or("paused"));
    let id = q::upsert_group_proposal(&state.pool, run.id, group, ids_json.as_deref(), action, stored_target, stored_state, text, now_ms()).await?;
    Ok(json!({"shown": true, "proposal_id": id}))
}

pub async fn resolve_ids(state: &AppState, p: &ProposalRow) -> ServiceResult<Vec<i64>> {
    let key = p.group_key.as_deref().unwrap_or("");
    let wanted: Option<Vec<i64>> = p.transcript_ids.as_deref().and_then(|j| serde_json::from_str(j).ok());
    let all = groups(state).await?;
    let ids: Vec<i64> = all.iter().filter(|g| g.key == key).flat_map(|g| g.sessions.iter()).filter(|s| wanted.as_ref().is_none_or(|w| w.contains(&s.id))).map(|s| s.id).collect();
    if ids.is_empty() {
        return Err(ServiceError::Conflict(format!("no unsorted session of group {key} is left for this proposal")));
    }
    Ok(ids)
}

fn change_of(out: transcript_change::TranscriptChangeOut, topic_id: Option<i64>) -> ChangeOut {
    ChangeOut { id: out.id, dry_run: out.dry_run, changed: out.changed, action: out.action, topic_id, summary: out.summary, plan: out.plan, hint: out.hint, transcript_ids: out.transcript_ids }
}

pub async fn apply_group(state: &AppState, p: &ProposalRow, action: &str, target: Option<&str>, actor: &str, dry_run: bool) -> ServiceResult<ChangeOut> {
    let ids = resolve_ids(state, p).await?;
    match action {
        "attach_session" => {
            let topic = resolve_target(state, target).await?;
            let out = transcript_change::attach_with(state, &ids, &topic.name, None, actor, Some(p.id), dry_run).await?;
            Ok(change_of(out, Some(topic.id)))
        }
        "new_topic" => {
            let name = topics::valid_name(target.unwrap_or(""))?;
            let topic_state = p.topic_state.as_deref().unwrap_or("paused");
            if topics_q::get_topic_by_name(&state.pool, &name).await?.is_some() {
                return Err(ServiceError::Conflict(format!("topic {name} already exists; edit the proposal to attach_session")));
            }
            if dry_run {
                let plan = vec![format!("create the {topic_state} task topic {name}"), format!("link {} session(s) (and their subagents) to its thread and import their events", ids.len())];
                return Ok(ChangeOut { id: None, dry_run: true, changed: true, action: "new_topic".into(), topic_id: None, summary: format!("new topic {name} with {} session(s)", ids.len()), plan, hint: Some("nothing changed yet; send dry_run false to apply".into()), transcript_ids: ids });
            }
            let view = topics::create(state, &name, TopicKind::Task, None).await?;
            if topic_state != "active" {
                topics_q::set_topic_state(&state.pool, view.topic.id, topic_state, now_ms()).await?;
            }
            let out = transcript_change::attach_with(state, &ids, &view.topic.name, None, actor, Some(p.id), false).await?;
            let mut change = change_of(out, Some(view.topic.id));
            change.action = "new_topic".into();
            change.summary = format!("new topic {name}: {}", change.summary);
            Ok(change)
        }
        "cull" => {
            let reason = clip_chars(target.unwrap_or(&p.reason).trim(), REASON_MAX);
            let reason = if reason.is_empty() { "culled by sort".to_string() } else { reason };
            let out = transcript_change::cull_many(state, &ids, &reason, actor, Some(p.id), dry_run).await?;
            Ok(change_of(out, None))
        }
        other => Err(ServiceError::BadRequest(format!("unknown session action {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join("claude/scratch/x")).unwrap();
        std::fs::create_dir_all(home.join("proj/repo/src/deep")).unwrap();
        std::fs::create_dir_all(home.join("proj/repo/.git")).unwrap();
        std::fs::create_dir_all(home.join("proj/wt/sub")).unwrap();
        std::fs::write(home.join("proj/wt/.git"), "gitdir: x").unwrap();
        std::fs::create_dir_all(home.join("plain/dir")).unwrap();
        std::fs::create_dir_all(home.join(".git")).unwrap();
        (dir, home)
    }

    #[test]
    fn keys_follow_git_top_level_home_and_scratch() {
        let (_d, home) = tree();
        let k = |p: &Path| group_key(Some(&p.to_string_lossy()), &home);
        assert_eq!(k(&home), "home");
        assert_eq!(k(&home.join("claude/scratch/x")), "scratch");
        assert_eq!(k(&home.join("claude/scratch")), "scratch");
        assert_eq!(k(&home.join("proj/repo/src/deep")), home.join("proj/repo").to_string_lossy());
        assert_eq!(k(&home.join("proj/repo")), home.join("proj/repo").to_string_lossy());
        assert_eq!(k(&home.join("proj/wt/sub")), home.join("proj/wt").to_string_lossy());
        assert_eq!(k(&home.join("plain/dir")), home.join("plain/dir").to_string_lossy());
        assert_eq!(k(&home.join("gone/away")), home.join("gone/away").to_string_lossy());
        assert_eq!(group_key(None, &home), "unknown");
        assert_eq!(group_key(Some("  "), &home), "unknown");
    }

    #[test]
    fn session_actions_are_validated() {
        assert!(validate_session_action("cull", None).is_ok());
        assert!(validate_session_action("attach_session", Some("t")).is_ok());
        assert!(validate_session_action("attach_session", None).is_err());
        assert!(validate_session_action("new_topic", Some(" ")).is_err());
        assert!(validate_session_action("area", None).is_err());
    }

    #[test]
    fn prompt_names_the_button_the_actions_and_the_cull_rule() {
        let p = prompt(2, "/s/1", true);
        for a in SESSION_ACTIONS {
            assert!(p.contains(a));
        }
        assert!(p.contains("propose-session-sort") && p.contains("2 groups") && p.contains("under 5 user messages"));
    }

    #[test]
    fn tool_search_is_named_only_when_the_engine_has_it() {
        assert!(prompt(2, "/s/1", true).contains("(load it with ToolSearch first)"));
        assert!(!prompt(2, "/s/1", false).contains("ToolSearch"));
    }

    #[test]
    fn session_ids_parse_dedupe_and_reject_junk() {
        assert_eq!(session_ids_of(Some(&json!({"sessions": [3, 1, 3]}))).unwrap(), Some(vec![1, 3]));
        assert_eq!(session_ids_of(Some(&json!({"sessions": []}))).unwrap(), None);
        assert_eq!(session_ids_of(Some(&json!({}))).unwrap(), None);
        assert!(session_ids_of(Some(&json!({"sessions": ["a"]}))).is_err());
        assert!(session_ids_of(Some(&json!({"sessions": 4}))).is_err());
    }
}
