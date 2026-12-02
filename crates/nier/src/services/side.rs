use crate::AppState;
use crate::db::{topics as topics_q, workers as workers_q};
use crate::error::{ServiceError, ServiceResult};
use async_trait::async_trait;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub const SIDE_TIMEOUT: Duration = Duration::from_secs(120);
const QUESTION_MAX: usize = 4000;

#[derive(Debug)]
pub enum SideError {
    Timeout,
    Failed(String),
}

#[async_trait]
pub trait SideRunner: Send + Sync {
    async fn ask(&self, claude_bin: &str, cwd: &Path, session: &str, model: &str, question: &str) -> Result<String, SideError>;
}

pub struct ClaudeSideRunner {
    pub timeout: Duration,
}

impl Default for ClaudeSideRunner {
    fn default() -> Self {
        Self { timeout: SIDE_TIMEOUT }
    }
}

pub fn side_args(session: &str, model: &str, question: &str) -> Vec<String> {
    [
        "-p",
        "--resume",
        session,
        "--fork-session",
        "--no-session-persistence",
        "--tools",
        "",
        "--model",
        model,
        "--settings",
        "{\"disableAllHooks\":true}",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--",
        question,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

#[async_trait]
impl SideRunner for ClaudeSideRunner {
    async fn ask(&self, claude_bin: &str, cwd: &Path, session: &str, model: &str, question: &str) -> Result<String, SideError> {
        let mut cmd = tokio::process::Command::new(claude_bin);
        cmd.args(side_args(session, model, question)).current_dir(cwd).stdin(std::process::Stdio::null()).kill_on_drop(true);
        let out = match tokio::time::timeout(self.timeout, cmd.output()).await {
            Err(_) => return Err(SideError::Timeout),
            Ok(Err(e)) => return Err(SideError::Failed(format!("claude did not start: {e}"))),
            Ok(Ok(o)) => o,
        };
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !out.status.success() || text.is_empty() {
            let err = String::from_utf8_lossy(&out.stderr);
            let err = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("no answer");
            return Err(SideError::Failed(err.chars().take(300).collect()));
        }
        Ok(text)
    }
}

pub fn real() -> Arc<dyn SideRunner> {
    Arc::new(ClaudeSideRunner::default())
}

pub async fn ask(state: &AppState, thread_id: i64, question: &str) -> ServiceResult<String> {
    let question = question.trim();
    if question.is_empty() {
        return Err(ServiceError::BadRequest("question is empty".into()));
    }
    if question.chars().count() > QUESTION_MAX {
        return Err(ServiceError::BadRequest(format!("question is longer than {QUESTION_MAX} characters")));
    }
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    match topic.engine.as_str() {
        "claude-code" => {}
        "pi" => return Err(ServiceError::Conflict("pi has no side questions".into())),
        other => return Err(ServiceError::Conflict(format!("{other} has no side questions"))),
    }
    let running = state.workers.get(thread_id).and_then(|r| r.status.lock().unwrap().session_id.clone());
    let session = match running {
        Some(s) => s,
        None => workers_q::sessions_for_thread(&state.pool, thread_id).await?.into_iter().next().ok_or_else(|| ServiceError::Conflict("no session yet".into()))?,
    };
    let model = topic.model.clone().unwrap_or_else(|| state.config.default_model.clone());
    match state.side.ask(&state.config.claude_bin, Path::new(&topic.folder), &session, &model, question).await {
        Ok(answer) => Ok(answer),
        Err(SideError::Timeout) => Err(ServiceError::Timeout("the side question took longer than 120 seconds".into())),
        Err(SideError::Failed(e)) => Err(ServiceError::Internal(format!("side question failed: {e}"))),
    }
}
