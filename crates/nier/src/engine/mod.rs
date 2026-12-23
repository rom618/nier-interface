pub mod agy;
pub mod claude_code;
pub mod codex;
pub mod common;
pub mod fake;
pub mod kind;
pub mod multi;
pub mod parse;
pub mod pi;
pub mod profile;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

pub use kind::EngineKind;
pub use profile::{EngineProfile, profile_of};

pub fn transcript_parser(engine: &str) -> Option<Box<dyn parse::LineParser + Send>> {
    profile_of(engine).and_then(|p| p.parser).map(|make| make())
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

pub fn is_app_message(body: &serde_json::Value) -> bool {
    ["sent_text", "text"].iter().any(|k| body.get(k).and_then(serde_json::Value::as_str).is_some_and(|t| t.trim_start().starts_with(APP_LABEL)))
}

pub fn is_internal(text: &str) -> bool {
    without_app_label(text).starts_with(INTERNAL_MARKER)
}

pub fn context_window(engine: &str, model: &str) -> i64 {
    match profile_of(engine) {
        Some(p) => (p.context_window)(model),
        None => profile::fallback_window(model),
    }
}

pub fn capabilities_of(engine: &str) -> &'static [&'static str] {
    profile_of(engine).map_or(&[], |p| p.capabilities)
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("engine: {0}")]
    Failed(String),
    #[error("no such worker: {0}")]
    NoWorker(String),
    #[error("worker produced no transcript (trust dialog or crash)")]
    StartBlocked,
    #[error("the worker's Claude Code showed no input box within {0} s")]
    NotReady(u64),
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
    Enter,
    PlanChoice(u8),
    ClearInput(u16),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputBox {
    Unreadable,
    Hidden,
    Dialog,
    Busy,
    Text(String),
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
    ContextUsed { tokens: i64 },
    Skills { list: Vec<(String, String)> },
    Unknown { kind: String },
    Unreadable { message: String },
    CatchUp { restore_until: u64, until: u64 },
    Followed { offset: u64 },
    CaughtUp,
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
    /// `last_stored` is the source uuid of the last event of the thread already in the database: where an engine with no saved read position resumes.
    async fn attach_from(&self, name: &str, cwd: &Path, session_id: Option<&str>, _last_stored: Option<&str>) -> EngineResult<WorkerHandle> {
        self.attach(name, cwd, session_id).await
    }
    /// The pump has stored every event before `offset`; the engine may save it as its read position.
    async fn followed(&self, _handle: &WorkerHandle, _offset: u64) {}
    async fn send(&self, handle: &WorkerHandle, text: &str) -> EngineResult<()>;
    async fn events(&self, handle: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>>;
    async fn request_handoff(&self, handle: &WorkerHandle, path: &Path) -> EngineResult<()>;
    async fn press(&self, handle: &WorkerHandle, key: Key) -> EngineResult<()>;
    async fn interrupt(&self, handle: &WorkerHandle) -> EngineResult<()> {
        self.press(handle, Key::Escape).await
    }
    async fn input_box(&self, _handle: &WorkerHandle) -> InputBox {
        InputBox::Unreadable
    }
    /// The assistant text drawn above an open question dialog: `None` when no dialog is on screen, `Some("")` when it has no text above it.
    async fn dialog_text(&self, _handle: &WorkerHandle) -> EngineResult<Option<String>> {
        Ok(None)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrappers_keep_their_fallbacks() {
        assert!(transcript_parser("claude-code").is_some() && transcript_parser("pi").is_some() && transcript_parser("codex").is_some());
        assert!(transcript_parser("agy").is_none() && transcript_parser("unknown").is_none());
        assert_eq!(context_window("agy", "m"), 1_048_576);
        assert_eq!(context_window("pi", "m"), 200_000);
        assert_eq!(context_window("codex", "m[1m]"), 1_000_000);
        assert_eq!(context_window("unknown", "m"), 200_000);
        assert_eq!(context_window("unknown", "m[1m]"), 1_000_000);
        assert!(capabilities_of("unknown").is_empty());
        let background: Vec<bool> = ["claude-code", "pi", "codex", "agy", "unknown"].iter().map(|e| capabilities_of(e).contains(&"background")).collect();
        assert_eq!(background, [true, false, false, false, false]);
        assert!(capabilities_of("claude-code").contains(&"fork") && capabilities_of("agy").contains(&"compact") && capabilities_of("pi").contains(&"steer") && capabilities_of("codex").contains(&"resume"));
    }
}
