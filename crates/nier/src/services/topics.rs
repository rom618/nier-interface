use crate::AppState;
use crate::db::{now_ms, topics as q};
pub use crate::db::topics::ThreadRow;
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_change::{self, FileMove};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TopicKind {
    Area,
    Task,
    General,
    Chat,
}

impl TopicKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TopicKind::Area => "area",
            TopicKind::Task => "task",
            TopicKind::General => "general",
            TopicKind::Chat => "chat",
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct ThreadView {
    #[serde(flatten)]
    pub thread: q::ThreadRow,
    pub live: String,
    pub last_activity: Option<i64>,
    pub model_effective: Option<String>,
    pub effort_effective: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct TopicView {
    #[serde(flatten)]
    pub topic: q::TopicRow,
    pub last_line: Option<String>,
    pub threads: Vec<ThreadView>,
    pub open_items: i64,
    pub blocking_items: i64,
    pub needs_you: bool,
    pub started: bool,
    pub last_activity: Option<i64>,
    pub moved_to: Option<q::MovedTo>,
}

#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct InfoPatch {
    pub goal: Option<String>,
    pub notes: Option<String>,
    pub doc_page: Option<String>,
}

#[derive(Serialize, ToSchema, Debug, PartialEq)]
pub struct OpenOut {
    pub id: i64,
    pub folder: String,
    pub created: bool,
    pub live_worker: bool,
}

pub const GOAL_MAX_CHARS: usize = 300;
pub const NOTES_MAX_BYTES: usize = 20 * 1024;
pub const STALE_ITEM_MS: i64 = 3 * 24 * 3600 * 1000;
pub const BLOCK_ITEMS: i64 = 10;
pub const BLOCK_NOTES_BYTES: usize = 1500;

pub async fn thread_views(state: &AppState, rows: Vec<q::ThreadRow>, activity: &[(i64, i64)]) -> ServiceResult<Vec<ThreadView>> {
    let mut out = Vec::new();
    for thread in rows {
        let live = crate::services::live::thread_live(state, &thread).await?.to_string();
        let last_activity = activity.iter().find(|(id, _)| *id == thread.id).map(|(_, ts)| *ts);
        let (model_effective, effort_effective) = (crate::services::worker_spec::effective_model(state, &thread), crate::services::worker_spec::effective_effort(state, &thread));
        out.push(ThreadView { thread, live, last_activity, model_effective, effort_effective });
    }
    Ok(out)
}

pub async fn set_topic_archived(state: &AppState, topic_id: i64, archived: bool) -> ServiceResult<TopicView> {
    change_archived(state, topic_id, archived).await?;
    state.bus.send(crate::services::stream::StreamMsg::Topics);
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    view(state, topic).await
}

pub async fn archive(state: &AppState, topic_id: i64) -> ServiceResult<TopicView> {
    crate::services::topic_change::quiesce(state, topic_id).await?;
    set_topic_archived(state, topic_id, true).await
}

pub async fn change_archived(state: &AppState, topic_id: i64, archived: bool) -> ServiceResult<Vec<FileMove>> {
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let target = if archived { "archived" } else { "active" };
    if topic.state == target {
        return Ok(Vec::new());
    }
    if !archived {
        q::set_topic_state(&state.pool, topic_id, target, now_ms()).await?;
        crate::services::model::laposte::topics_changed(state);
        return Ok(Vec::new());
    }
    let trashed = topic_change::trash_tmp(&crate::services::topic_files::scratch_dir(&state.config, topic.id), now_ms())?;
    if let Err(e) = q::set_topic_state(&state.pool, topic_id, target, now_ms()).await {
        topic_change::revert_moves(&trashed);
        return Err(e.into());
    }
    crate::services::slots::release(state, topic_id).await?;
    for t in q::threads_of_topic(&state.pool, topic_id).await? {
        state.retire_thread(t.id).await;
    }
    crate::services::model::laposte::topics_changed(state);
    Ok(trashed)
}

pub fn valid_name(name: &str) -> ServiceResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.contains('/') || name.contains('\n') {
        return Err(ServiceError::BadRequest("name must be 1 to 100 characters without slash or newline".into()));
    }
    Ok(name.to_string())
}

pub fn folder_slug(name: &str) -> String {
    let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    slug.trim_matches('-').to_string()
}

pub fn needs_you(blocking: i64, stale: i64) -> bool {
    blocking > 0 || stale > 0
}

pub async fn view(state: &AppState, topic: q::TopicRow) -> ServiceResult<TopicView> {
    let last_line = q::last_line(&state.pool, topic.id).await?;
    let activity = q::thread_activity(&state.pool, topic.id).await?;
    let threads = thread_views(state, q::threads_of_topic(&state.pool, topic.id).await?, &activity).await?;
    let last_activity = activity.iter().map(|(_, ts)| *ts).max();
    let counts = q::item_counts(&state.pool, topic.id, now_ms() - STALE_ITEM_MS, last_activity).await?;
    let moved_to = if threads.is_empty() { q::moved_to(&state.pool, topic.id).await? } else { None };
    Ok(TopicView {
        topic,
        last_line,
        threads,
        open_items: counts.open,
        blocking_items: counts.blocking,
        needs_you: needs_you(counts.blocking, counts.stale),
        started: last_activity.is_some(),
        last_activity,
        moved_to,
    })
}

pub fn valid_doc_page(page: &str, repos: &[std::path::PathBuf]) -> bool {
    let mut parts = page.split('/');
    let (Some(repo), Some("topics")) = (parts.next(), parts.next()) else { return false };
    let rest: Vec<&str> = parts.collect();
    page.ends_with(".md")
        && !rest.is_empty()
        && rest.iter().all(|p| !p.is_empty() && *p != "..")
        && repos.iter().any(|r| r.file_name().is_some_and(|n| n.to_string_lossy() == repo))
}

pub async fn set_info(state: &AppState, topic_id: i64, patch: InfoPatch) -> ServiceResult<TopicView> {
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let (goal, notes, doc_page) = checked_info(state, &topic, patch)?;
    q::set_info(&state.pool, topic_id, goal.as_deref(), notes.as_deref(), doc_page.as_deref(), now_ms()).await?;
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    view(state, topic).await
}

pub fn checked_info(state: &AppState, topic: &q::TopicRow, patch: InfoPatch) -> ServiceResult<(Option<String>, Option<String>, Option<String>)> {
    let pick = |new: Option<String>, old: Option<String>| match new {
        Some(v) if v.trim().is_empty() => None,
        Some(v) => Some(v.trim().to_string()),
        None => old,
    };
    let goal = pick(patch.goal, topic.goal.clone());
    let notes = pick(patch.notes, topic.notes.clone());
    let doc_page = pick(patch.doc_page, topic.doc_page.clone());
    if goal.as_ref().is_some_and(|g| g.chars().count() > GOAL_MAX_CHARS || g.contains('\n')) {
        return Err(ServiceError::BadRequest(format!("goal must be one line of at most {GOAL_MAX_CHARS} characters")));
    }
    if notes.as_ref().is_some_and(|n| n.len() > NOTES_MAX_BYTES) {
        return Err(ServiceError::BadRequest("notes are over 20 KB".into()));
    }
    if doc_page.as_ref().is_some_and(|d| doc_page_changed(d, topic) && !valid_doc_page(d, &state.config.docs_repos)) {
        return Err(ServiceError::BadRequest("doc_page must be <repo>/topics/...md of a docs repo".into()));
    }
    Ok((goal, notes, doc_page))
}

fn doc_page_changed(page: &str, topic: &q::TopicRow) -> bool {
    topic.doc_page.as_deref() != Some(page)
}

pub async fn topic_block(state: &AppState, topic: &q::TopicRow, engine: &str) -> ServiceResult<crate::services::bootstrap::TopicBlock> {
    let items = q::open_todo_items(&state.pool, topic.id, BLOCK_ITEMS).await?;
    let open_total = q::open_todo_total(&state.pool, topic.id).await?;
    let chat_topics = if topic.kind == TopicKind::Chat.as_str() { Some(chat_topic_list(state, crate::services::bootstrap::MAX_CHAT_TOPICS).await?.into_iter().map(|t| (t.id, t.name, t.goal)).collect()) } else { None };
    Ok(crate::services::bootstrap::TopicBlock {
        name: topic.name.clone(),
        id: topic.id,
        goal: topic.goal.clone(),
        doc_page: topic.doc_page.clone(),
        notes: topic.notes.clone(),
        open_items: items.into_iter().map(|i| (i.id, i.short)).collect(),
        open_total,
        folder: topic.folder.clone(),
        scratch: crate::services::topic_files::scratch_dir(&state.config, topic.id).to_string_lossy().into_owned(),
        tasks: chat_topics.is_none() && state.engine.has(engine, "tasks"),
        chat_topics,
    })
}

pub async fn chat_topic_list(state: &AppState, limit: usize) -> ServiceResult<Vec<q::TopicRow>> {
    let mut out = Vec::new();
    for t in q::list_topics(&state.pool).await? {
        if t.state == "archived" || t.kind == TopicKind::Chat.as_str() || crate::services::run_topic::is_run_topic(state, t.id).await {
            continue;
        }
        out.push(t);
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

pub async fn list(state: &AppState) -> ServiceResult<Vec<TopicView>> {
    let mut out = Vec::new();
    for topic in q::list_topics(&state.pool).await? {
        out.push(view(state, topic).await?);
    }
    Ok(out)
}

pub async fn create(state: &AppState, name: &str, kind: TopicKind, parent_topic: Option<i64>) -> ServiceResult<TopicView> {
    create_with_engine(state, name, kind, parent_topic, None).await
}

pub async fn create_with_engine(state: &AppState, name: &str, kind: TopicKind, parent_topic: Option<i64>, engine: Option<&str>) -> ServiceResult<TopicView> {
    if kind == TopicKind::Chat {
        return Err(ServiceError::BadRequest("the Chat topic is made by the server at startup only".into()));
    }
    create_any(state, name, kind, parent_topic, engine).await
}

pub const CHAT_NAME: &str = "Chat";

pub async fn chat(state: &AppState) -> ServiceResult<(q::TopicRow, i64)> {
    let topic = q::chat_topic(&state.pool).await?.ok_or(ServiceError::NotFound)?;
    let thread = q::threads_of_topic(&state.pool, topic.id).await?.into_iter().next().ok_or(ServiceError::NotFound)?;
    Ok((topic, thread.id))
}

pub async fn ensure_chat(state: &AppState) -> ServiceResult<()> {
    if q::chat_topic(&state.pool).await?.is_some() {
        return Ok(());
    }
    let mut name = CHAT_NAME.to_string();
    while q::get_topic_by_name(&state.pool, &name).await?.is_some() {
        name.push_str("-nier");
    }
    create_any(state, &name, TopicKind::Chat, None, None).await?;
    Ok(())
}

async fn create_any(state: &AppState, name: &str, kind: TopicKind, parent_topic: Option<i64>, engine: Option<&str>) -> ServiceResult<TopicView> {
    let name = valid_name(name)?;
    if let Some(e) = engine.filter(|e| !crate::services::topic_ops::is_engine(e)) {
        return Err(ServiceError::BadRequest(format!("unknown engine {e}")));
    }
    let now = now_ms();
    if let Some(parent_id) = parent_topic {
        let parent = q::get_topic(&state.pool, parent_id).await?.ok_or(ServiceError::NotFound)?;
        if parent.kind != TopicKind::Area.as_str() {
            return Err(ServiceError::BadRequest("threads are added to area topics only".into()));
        }
        let existing = q::threads_of_topic(&state.pool, parent.id).await?;
        if existing.iter().any(|t| t.title == name) {
            return Err(ServiceError::Conflict("thread exists".into()));
        }
        q::insert_thread(&state.pool, parent.id, None, &name, 0, engine.unwrap_or(&parent.default_engine), now).await?;
        q::touch_topic(&state.pool, parent.id, now).await?;
        let parent = q::get_topic(&state.pool, parent.id).await?.ok_or(ServiceError::NotFound)?;
        state.bus.send(crate::services::stream::StreamMsg::Topics);
        return view(state, parent).await;
    }
    if q::get_topic_by_name(&state.pool, &name).await?.is_some() {
        return Err(ServiceError::Conflict("topic exists".into()));
    }
    let topic = q::create_in(&state.pool, &name, kind.as_str(), &state.config.topics_dir, state.config.permission_judge.new_topic_mode(), engine.unwrap_or(crate::engine::EngineKind::DEFAULT.id()), now).await?;
    crate::services::topic_files::ensure_layout(&crate::services::topic_files::Areas::of(&state.config, topic.id, &topic.folder)).map_err(|e| ServiceError::Internal(format!("create folder: {e}")))?;
    q::insert_thread(&state.pool, topic.id, None, &name, 0, &topic.default_engine, now).await?;
    crate::services::model::laposte::topics_changed(state);
    state.bus.send(crate::services::stream::StreamMsg::Topics);
    view(state, topic).await
}

pub const GENERAL_NAME: &str = "General";

pub async fn find_general(state: &AppState) -> ServiceResult<Option<q::TopicRow>> {
    Ok(q::general_topic(&state.pool).await?)
}

pub async fn general(state: &AppState) -> ServiceResult<q::TopicRow> {
    let Some(found) = find_general(state).await? else {
        return Ok(create(state, GENERAL_NAME, TopicKind::General, None).await?.topic);
    };
    if found.name != GENERAL_NAME && q::get_topic_by_name(&state.pool, GENERAL_NAME).await?.is_none() {
        q::rename(&state.pool, found.id, GENERAL_NAME, now_ms()).await?;
    }
    if found.kind != TopicKind::General.as_str() {
        q::set_kind(&state.pool, found.id, TopicKind::General.as_str(), now_ms()).await?;
    }
    q::get_topic(&state.pool, found.id).await?.ok_or(ServiceError::NotFound)
}

pub fn match_name<'a>(topics: &'a [q::TopicRow], name: &str, fuzzy: bool) -> Vec<&'a q::TopicRow> {
    let exact: Vec<&q::TopicRow> = topics.iter().filter(|t| t.name == name).collect();
    if !exact.is_empty() {
        return exact;
    }
    let lower = name.to_lowercase();
    let folded: Vec<&q::TopicRow> = topics.iter().filter(|t| t.name.to_lowercase() == lower).collect();
    if !folded.is_empty() {
        return folded;
    }
    if !fuzzy {
        return Vec::new();
    }
    topics.iter().filter(|t| t.name.to_lowercase().contains(&lower)).collect()
}

pub async fn open(state: &AppState, name: &str, create_missing: bool) -> ServiceResult<OpenOut> {
    let name = valid_name(name)?;
    let all = q::list_topics(&state.pool).await?;
    let found = match_name(&all, &name, !create_missing);
    let (topic, created) = match found.as_slice() {
        [one] => ((*one).clone(), false),
        [] if create_missing => {
            let view = create(state, &name, TopicKind::Task, None).await?;
            (view.topic, true)
        }
        [] => return Err(ServiceError::NotFound),
        many => {
            let names: Vec<String> = many.iter().take(10).map(|t| format!("{} {} ({}, {})", t.id, t.name, t.kind, t.state)).collect();
            return Err(ServiceError::Ambiguous(format!("{} topics match {name}", many.len()), names));
        }
    };
    if std::path::Path::new(&topic.folder).starts_with(&state.config.topics_dir) {
        crate::services::topic_files::ensure_layout(&crate::services::topic_files::Areas::of(&state.config, topic.id, &topic.folder)).map_err(|e| ServiceError::Internal(format!("create folder: {e}")))?;
    }
    let mut live_worker = false;
    for t in q::threads_of_topic(&state.pool, topic.id).await? {
        live_worker |= crate::db::workers::live_for_thread(&state.pool, t.id).await?.is_some();
    }
    Ok(OpenOut { id: topic.id, folder: topic.folder, created, live_worker })
}

pub async fn set_thread_state(state: &AppState, thread_id: i64, new_state: &str) -> ServiceResult<q::ThreadRow> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if new_state != "active" && state.has_open_tool_call(thread_id).await {
        return Err(ServiceError::Conflict("a tool is running".into()));
    }
    if thread.state != new_state {
        q::set_thread_state(&state.pool, thread_id, new_state).await?;
        let topic_state = if q::count_threads_not_done(&state.pool, thread.topic_id).await? == 0 { "done" } else { "active" };
        q::set_topic_state(&state.pool, thread.topic_id, topic_state, now_ms()).await?;
    }
    if new_state != "active" {
        let state = state.clone();
        tokio::spawn(async move { state.retire_thread(thread_id).await });
    }
    q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_replaces_odd_characters() {
        assert_eq!(folder_slug("Dot Files / x"), "dot-files---x");
        assert_eq!(folder_slug("-cc_interface-"), "cc_interface");
    }

    #[test]
    fn needs_you_rules() {
        assert!(needs_you(1, 0));
        assert!(needs_you(0, 2));
        assert!(!needs_you(0, 0));
    }

    #[test]
    fn doc_page_rules() {
        let repos = vec![std::path::PathBuf::from("/opt/infra"), std::path::PathBuf::from("/home/x/notes")];
        assert!(valid_doc_page("notes/topics/nier-interface.md", &repos));
        assert!(valid_doc_page("infra/topics/a/index.md", &repos));
        for bad in ["notes/topics/a.txt", "other/topics/a.md", "notes/notes/a.md", "notes/topics/../a.md", "notes/topics/.md/", "notes/topics", "topics/a.md", ""] {
            assert!(!valid_doc_page(bad, &repos), "{bad}");
        }
    }

    fn row(id: i64, name: &str) -> q::TopicRow {
        q::TopicRow { id, name: name.into(), kind: "task".into(), state: "active".into(), folder: String::new(), perm_mode: "default".into(), created: 0, updated: 0, goal: None, notes: None, doc_page: None, private: false, default_engine: "claude-code".into() }
    }

    #[test]
    fn open_matches_exact_then_case_then_substring() {
        let all = vec![row(1, "nier"), row(2, "Nier-interface"), row(3, "network")];
        assert_eq!(match_name(&all, "nier", true).iter().map(|t| t.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(match_name(&all, "NETWORK", true).iter().map(|t| t.id).collect::<Vec<_>>(), vec![3]);
        assert_eq!(match_name(&all, "interface", true).iter().map(|t| t.id).collect::<Vec<_>>(), vec![2]);
        assert_eq!(match_name(&all, "n", true).iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert!(match_name(&all, "zzz", true).is_empty());
    }

    #[test]
    fn name_rules() {
        assert!(valid_name("  ").is_err());
        assert!(valid_name("a/b").is_err());
        assert!(valid_name(&"x".repeat(101)).is_err());
        assert_eq!(valid_name(" ok ").unwrap(), "ok");
    }
}
