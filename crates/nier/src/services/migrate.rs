use crate::AppState;
use crate::db::{now_ms, topics as q};
use crate::error::ServiceResult;
use crate::services::topics::TopicKind;

pub async fn import_folders(state: &AppState) -> ServiceResult<usize> {
    let dir = &state.config.legacy_issues_dir;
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
