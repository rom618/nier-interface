use crate::AppState;

pub async fn daily(state: &AppState) {
    let now = crate::db::now_ms();
    if let Err(e) = crate::services::retention::run(state, false, now).await {
        tracing::warn!(error = %e, "retention failed");
    }
    if let Err(e) = crate::services::large_files::run(state, false).await {
        tracing::warn!(error = %e, "large file upkeep failed");
    }
    if let Err(e) = crate::services::culled_cleanup::run(state, false, now).await {
        tracing::warn!(error = %e, "culled cleanup failed");
    }
}

pub fn spawn_daily(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            daily(&state).await;
            tokio::time::sleep(std::time::Duration::from_secs(24 * 3600)).await;
        }
    })
}
