pub mod agy;
pub mod claude_code;
pub mod codex;
pub mod fake;
pub mod multi;
pub mod pi;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

pub fn transcript_parser(engine: &str) -> Option<Box<dyn claude_code::transcript::LineParser + Send>> {
    match engine {
        "claude-code" => Some(Box::new(claude_code::transcript::Parser::new())),
        "pi" => Some(Box::new(pi::transcript::PiParser::new())),
        "codex" => Some(Box::new(codex::CodexParser::new())),
        _ => None,
    }
}

pub const INTERNAL_MARKER: &str = "[nier-internal]";
// Starts with "<" on purpose: garde-fou does not count a message starting with "<" as words the person typed.
pub const APP_LABEL: &str = "<nier-app>Sent by the Nier app, not typed by the person.</nier-app>";

/// Claude Code turns a pasted tab into four spaces and drops a typed one, so Nier types a tab as four spaces and an echo is compared with tabs read so.
pub const TAB: &str = "    ";

pub fn from_app(text: &str) -> String {
    format!("{APP_LABEL}\n{text}")
}

pub fn without_app_label(text: &str) -> &str {
    let t = text.trim_start();
    t.strip_prefix(APP_LABEL).map(str::trim_start).unwrap_or(t)
}

pub fn is_internal(text: &str) -> bool {
    without_app_label(text).starts_with(INTERNAL_MARKER)
}

pub fn context_window(engine: &str, model: &str) -> i64 {
    match engine {
        "claude-code" => claude_code::adapter::context_window(model, std::env::var("CLAUDE_CODE_DISABLE_1M_CONTEXT").is_ok_and(|v| v == "1")),
        "agy" => 1_048_576,
        _ if model.contains("[1m]") => 1_000_000,
        _ => 200_000,
    }
}

pub fn capabilities_of(engine: &str) -> &'static [&'static str] {
    match engine {
        "claude-code" => claude_code::adapter::CAPABILITIES,
        "pi" => pi::CAPABILITIES,
        "codex" => codex::CAPABILITIES,
        "agy" => agy::CAPABILITIES,
        _ => &[],
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("engine: {0}")]
    Failed(String),
    #[error("no such worker: {0}")]
    NoWorker(String),
    #[error("worker produced no transcript (trust dialog or crash)")]
    StartBlocked,
    #[error("handoff file was not written")]
    HandoffMissing,
}

pub type EngineResult<T> = Result<T, EngineError>;

#[derive(Clone, Debug)]
pub struct WorkerSpec {
    pub name: String,
    pub cwd: PathBuf,
    pub model: String,
    pub effort: Option<String>,
    pub perm_mode: String,
    pub env: Vec<(String, String)>,
    pub settings_dir: PathBuf,
    pub bootstrap: Option<String>,
    pub extra_dirs: Vec<PathBuf>,
    pub allow_rules: Vec<String>,
    pub resume: Option<Resume>,
    pub ephemeral: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resume {
    pub session: String,
    pub fork: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    CtrlB,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerHandle {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EngineEventKind {
    UserText { text: String },
    HarnessText { text: String },
    AssistantText { text: String, message_id: Option<String>, stop_reason: Option<String> },
    ToolCall { id: String, name: String, input: Value },
    ToolResult { tool_use_id: String, content: String, is_error: bool },
    ShellOutput { stdout: String, stderr: String, cwd: Option<String> },
    Usage { model: String, input: i64, cache_write: i64, cache_read: i64, output: i64, message_id: String },
    Compacted,
    TurnEnd,
    Notice { text: String },
    ContextWindow { tokens: i64 },
    Skills { list: Vec<(String, String)> },
    Unknown { kind: String },
    Unreadable { message: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineEvent {
    pub uuid: Option<String>,
    pub ts: Option<i64>,
    pub kind: EngineEventKind,
}

impl EngineEvent {
    pub fn new(uuid: impl Into<Option<String>>, kind: EngineEventKind) -> Self {
        Self { uuid: uuid.into(), ts: None, kind }
    }
}

pub fn handoff_prompt(path: &Path) -> String {
    format!(
        "{APP_LABEL}\n{INTERNAL_MARKER} handoff. Write a handoff of this conversation to {} now: what was asked, what is done, \
         each request of the user that is not finished with where it stands and its progress from 0 to 5, \
         the next exact step, open questions and decisions, under 3 KB. Then reply with the single word: saved.",
        path.display()
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextRead {
    pub model: String,
    pub tokens: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRead {
    pub context: ContextRead,
    pub last_ts: Option<i64>,
}

#[async_trait]
pub trait Engine: Send + Sync {
    fn capabilities(&self, engine: &str) -> &'static [&'static str] {
        capabilities_of(engine)
    }
    fn has(&self, engine: &str, capability: &str) -> bool {
        self.capabilities(engine).contains(&capability)
    }
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle>;
    async fn attach(&self, name: &str, cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle>;
    async fn send(&self, handle: &WorkerHandle, text: &str) -> EngineResult<()>;
    async fn events(&self, handle: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>>;
    async fn request_handoff(&self, handle: &WorkerHandle, path: &Path) -> EngineResult<()>;
    async fn press(&self, handle: &WorkerHandle, key: Key) -> EngineResult<()>;
    async fn interrupt(&self, handle: &WorkerHandle) -> EngineResult<()> {
        self.press(handle, Key::Escape).await
    }
    async fn stop(&self, handle: &WorkerHandle) -> EngineResult<()>;
    async fn alive(&self, handle: &WorkerHandle) -> bool;
    async fn session_id(&self, handle: &WorkerHandle) -> Option<String>;
    async fn context(&self, _handle: &WorkerHandle, _cwd: &Path) -> Option<ContextRead> {
        None
    }
    async fn session_read(&self, _engine: &str, _session: &str, _cwd: &Path) -> Option<SessionRead> {
        None
    }
    async fn live_names(&self) -> Vec<String>;
    async fn kill(&self, name: &str) -> EngineResult<()>;
}
