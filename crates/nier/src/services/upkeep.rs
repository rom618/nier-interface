use crate::AppState;

pub async fn daily(state: &AppState) {
    let now = crate::db::now_ms();
    tracing::info!(target: "applog", component = "upkeep", "daily upkeep start");
    if let Err(e) = crate::services::retention::run(state, false, now).await {
        tracing::warn!(target: "applog", component = "upkeep", step = "retention", "daily upkeep step failed");
        tracing::warn!(error = %e, "retention failed");
    }
    if let Err(e) = crate::services::large_files::run(state, false).await {
        tracing::warn!(target: "applog", component = "upkeep", step = "large_files", "daily upkeep step failed");
        tracing::warn!(error = %e, "large file upkeep failed");
    }
    if let Err(e) = crate::services::culled_cleanup::run(state, false, now).await {
        tracing::warn!(target: "applog", component = "upkeep", step = "culled_cleanup", "daily upkeep step failed");
        tracing::warn!(error = %e, "culled cleanup failed");
    }
    match crate::services::snapshot::write(&state.config.db_path).await {
        Ok(path) => tracing::info!(snapshot = %path.display(), "daily database snapshot written"),
        Err(e) => {
            tracing::warn!(target: "applog", component = "upkeep", step = "snapshot", "daily upkeep step failed");
            tracing::warn!(error = %e, "daily database snapshot failed");
        }
    }
    if crate::services::scratch_sweep::enabled() {
        if let Err(e) = crate::services::scratch_sweep::run(state, false).await {
            tracing::warn!(target: "applog", component = "upkeep", step = "scratch_sweep", "daily upkeep step failed");
            tracing::warn!(error = %e, "scratch sweep failed");
        }
    }
    if let Err(e) = crate::services::applog::prune(state, now).await {
        tracing::warn!(target: "applog", component = "upkeep", step = "app_logs", "daily upkeep step failed");
        tracing::warn!(error = %e, "app log retention failed");
    }
    crate::services::claude_version::check(state).await;
    if let Err(e) = remove_old_handoffs(state).await {
        tracing::warn!(target: "applog", component = "upkeep", step = "handoffs", "daily upkeep step failed");
        tracing::warn!(error = %e, "old handoff cleanup failed");
    }
    tracing::info!(target: "applog", component = "upkeep", ms = (crate::db::now_ms() - now).max(0), "daily upkeep done");
}

pub async fn remove_old_handoffs(state: &AppState) -> crate::error::ServiceResult<usize> {
    let mut total = 0;
    for t in crate::db::topics::list_topics(&state.pool).await? {
        let folder = std::path::Path::new(&t.folder);
        if !folder.starts_with(&state.config.topics_dir) {
            continue;
        }
        match crate::services::bootstrap::remove_folder_level_handoffs(folder) {
            Ok(0) => {}
            Ok(n) => {
                tracing::info!(topic = t.id, removed = n, "folder-level handoffs removed");
                total += n;
            }
            Err(e) => tracing::warn!(error = %e, topic = t.id, "folder-level handoffs were not removed"),
        }
    }
    Ok(total)
}

pub fn spawn_daily(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            daily(&state).await;
            tokio::time::sleep(std::time::Duration::from_secs(24 * 3600)).await;
        }
    })
}
