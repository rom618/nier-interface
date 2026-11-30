use crate::AppState;
use crate::db::{now_ms, topics as q};
use crate::error::{ServiceError, ServiceResult};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TopicKind {
    Area,
    Task,
    General,
}

impl TopicKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TopicKind::Area => "area",
            TopicKind::Task => "task",
            TopicKind::General => "general",
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct ThreadView {
    #[serde(flatten)]
    pub thread: q::ThreadRow,
    pub live: String,
}

#[derive(Serialize, ToSchema)]
pub struct TopicView {
    #[serde(flatten)]
    pub topic: q::TopicRow,
    pub last_line: Option<String>,
    pub threads: Vec<ThreadView>,
}

pub async fn thread_views(state: &AppState, rows: Vec<q::ThreadRow>) -> ServiceResult<Vec<ThreadView>> {
    let mut out = Vec::new();
    for thread in rows {
        let live = crate::services::live::thread_live(state, &thread).await?.to_string();
        out.push(ThreadView { thread, live });
    }
    Ok(out)
}

pub async fn set_topic_archived(state: &AppState, topic_id: i64, archived: bool) -> ServiceResult<TopicView> {
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    let target = if archived { "archived" } else { "active" };
    if topic.state != target {
        q::set_topic_state(&state.pool, topic_id, target, now_ms()).await?;
        if archived {
            crate::services::slots::release(state, topic_id).await?;
            for t in q::threads_of_topic(&state.pool, topic_id).await? {
                crate::services::workers::retire_thread(state, t.id).await;
            }
        }
    }
    let topic = q::get_topic(&state.pool, topic_id).await?.ok_or(ServiceError::NotFound)?;
    view(state, topic).await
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

pub async fn view(state: &AppState, topic: q::TopicRow) -> ServiceResult<TopicView> {
    let last_line = q::last_line(&state.pool, topic.id).await?;
    let threads = thread_views(state, q::threads_of_topic(&state.pool, topic.id).await?).await?;
    Ok(TopicView { topic, last_line, threads })
}

pub async fn list(state: &AppState) -> ServiceResult<Vec<TopicView>> {
    let mut out = Vec::new();
    for topic in q::list_topics(&state.pool).await? {
        out.push(view(state, topic).await?);
    }
    Ok(out)
}

pub async fn create(state: &AppState, name: &str, kind: TopicKind, parent_topic: Option<i64>) -> ServiceResult<TopicView> {
    let name = valid_name(name)?;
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
        q::insert_thread(&state.pool, parent.id, None, &name, 0, now).await?;
        q::touch_topic(&state.pool, parent.id, now).await?;
        let parent = q::get_topic(&state.pool, parent.id).await?.ok_or(ServiceError::NotFound)?;
        return view(state, parent).await;
    }
    if q::get_topic_by_name(&state.pool, &name).await?.is_some() {
        return Err(ServiceError::Conflict("topic exists".into()));
    }
    let slug = folder_slug(&name);
    if slug.is_empty() {
        return Err(ServiceError::BadRequest("name has no usable characters".into()));
    }
    let folder = state.config.issues_dir.join(&slug);
    std::fs::create_dir_all(&folder).map_err(|e| ServiceError::Internal(format!("create folder: {e}")))?;
    let topic = q::insert_topic(&state.pool, &name, kind.as_str(), &folder.to_string_lossy(), now).await?;
    q::insert_thread(&state.pool, topic.id, None, &name, 0, now).await?;
    view(state, topic).await
}

pub async fn import_folders(state: &AppState) -> ServiceResult<usize> {
    let dir = &state.config.issues_dir;
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(0) };
    let mut names: Vec<(String, std::path::PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(|n| (n.to_string(), e.path())))
        .collect();
    names.sort();
    let mut imported = 0;
    for (name, path) in names {
        let folder = path.to_string_lossy().to_string();
        if q::topic_exists_by_folder(&state.pool, &folder).await? || q::get_topic_by_name(&state.pool, &name).await?.is_some() {
            continue;
        }
        let now = now_ms();
        let topic = q::insert_topic(&state.pool, &name, TopicKind::Task.as_str(), &folder, now).await?;
        q::insert_thread(&state.pool, topic.id, None, &name, 0, now).await?;
        imported += 1;
    }
    Ok(imported)
}

pub async fn set_thread_state(state: &AppState, thread_id: i64, new_state: &str) -> ServiceResult<q::ThreadRow> {
    let thread = q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if new_state != "active" && crate::services::workers::has_open_tool_call(state, thread_id).await {
        return Err(ServiceError::Conflict("a tool is running".into()));
    }
    if thread.state != new_state {
        q::set_thread_state(&state.pool, thread_id, new_state).await?;
        let topic_state = if q::count_threads_not_done(&state.pool, thread.topic_id).await? == 0 { "done" } else { "active" };
        q::set_topic_state(&state.pool, thread.topic_id, topic_state, now_ms()).await?;
    }
    if new_state != "active" {
        let state = state.clone();
        tokio::spawn(async move { crate::services::workers::retire_thread(&state, thread_id).await });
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
    fn name_rules() {
        assert!(valid_name("  ").is_err());
        assert!(valid_name("a/b").is_err());
        assert!(valid_name(&"x".repeat(101)).is_err());
        assert_eq!(valid_name(" ok ").unwrap(), "ok");
    }
}
