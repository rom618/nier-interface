use crate::AppState;
use crate::db::items::NewItem;
use crate::db::topics as topics_q;
use crate::error::{ServiceError, ServiceResult};
use crate::platform::files;
use crate::services::items::{self, ItemView};
use std::path::PathBuf;

pub const ROOT_TEST_SCRIPT: &str = "#!/bin/bash\nid -u\n";

pub async fn root_test(state: &AppState, topic: &str) -> ServiceResult<ItemView> {
    if cfg!(windows) {
        return Err(ServiceError::Conflict("dev root-test is not available in Nier on Windows yet".into()));
    }
    let found = match topic.parse::<i64>() {
        Ok(id) => topics_q::get_topic(&state.pool, id).await?,
        Err(_) => topics_q::get_topic_by_name(&state.pool, topic).await?,
    };
    let topic = found.ok_or(ServiceError::NotFound)?;
    let dir = PathBuf::from(&topic.folder).join("pending");
    std::fs::create_dir_all(&dir).map_err(|e| ServiceError::Internal(format!("pending dir: {e}")))?;
    let script = dir.join("root-test.sh");
    std::fs::write(&script, ROOT_TEST_SCRIPT).map_err(|e| ServiceError::Internal(e.to_string()))?;
    files::set_executable(&script).map_err(|e| ServiceError::Internal(e.to_string()))?;
    let cmd = script.to_string_lossy().to_string();
    if let Some(open) = items::list(state, Some(topic.id), None, false).await?.into_iter().find(|i| i.cmd.as_deref() == Some(cmd.as_str())) {
        return Ok(open);
    }
    let thread = topics_q::threads_of_topic(&state.pool, topic.id).await?.into_iter().next().map(|t| t.id);
    let text = "Check root access: runs id -u as root (the system password dialog should appear)".to_string();
    items::create(
        state,
        NewItem { kind: "script".into(), short: items::short_of(&text), text, topic_id: Some(topic.id), thread_id: thread, blocking: true, cmd: Some(cmd), name: Some("root-test.sh".into()), what: Some("prints the user id; expected 0".into()), sudo: true, ..Default::default() },
    )
    .await
}
