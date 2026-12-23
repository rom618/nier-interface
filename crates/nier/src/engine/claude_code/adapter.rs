use crate::engine::common::jsonrpc::FOLLOWED;
use crate::engine::common::rt::{Feed, Workers};
use crate::util::sync::lock;
use super::pane::{activity_above_box, input_box_shown, input_box_text};
use super::tmux::{self, TmuxRunner};
use super::tail::{TailStart, resume_point};
use super::transcript::project_dir;
use crate::config::PermissionJudge;
use crate::engine::profile::FALLBACK_PREFIX as NAME_PREFIX;
use crate::engine::{ContextRead, Engine, SessionRead, EngineError, EngineEvent, EngineResult, InputBox, Key, WorkerHandle, WorkerSpec, handoff_prompt};
use async_trait::async_trait;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

pub const CTRL_B_PRESSES: usize = 1;
const DIALOG_HISTORY_LINES: u32 = 1000;
pub const CAPABILITIES: &[&str] = &["resume", "fork", "compact", "background", "tasks", "forms", "statusline", "permission_hold", "permission_modes", "warming", "models", "effort", "session_id", "tool_search", "steer"];

/// The window Claude Code gives a model (docs, model-config "Extended context"): 1M natively from Opus 4.7, Sonnet 5 and Haiku 5.5, for Fable and any id it does not recognise, 1M with `[1m]`; 200K for older models or with CLAUDE_CODE_DISABLE_1M_CONTEXT=1.
pub fn context_window(model: &str, no_1m: bool) -> i64 {
    let id = model.to_ascii_lowercase();
    if !no_1m && (id.contains("[1m]") || native_1m(&id)) { 1_000_000 } else { 200_000 }
}

fn native_1m(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("claude-") else { return true };
    let mut parts = rest.split('-');
    let family = parts.next().unwrap_or("");
    let version: Vec<u32> = parts.map_while(|p| if p.len() < 8 { p.parse().ok() } else { None }).collect();
    let at_least = |major: u32, minor: u32| (version.first().copied().unwrap_or(0), version.get(1).copied().unwrap_or(0)) >= (major, minor);
    match family {
        "opus" => at_least(4, 7),
        "sonnet" => at_least(5, 0),
        "haiku" => at_least(5, 5),
        f => !f.chars().all(|c| c.is_ascii_digit()),
    }
}

#[derive(Clone, Debug)]
pub struct AdapterConfig {
    pub claude_bin: String,
    pub projects_dir: PathBuf,
    pub workers_dir: PathBuf,
    pub nier_exe: PathBuf,
    pub socket: PathBuf,
    pub poll: Duration,
    pub paste_delay: Duration,
    pub ready_wait: Duration,
    pub stop_grace: Duration,
    pub handoff_wait: Duration,
    pub resume_settle: Duration,
    pub deny_rules: Vec<String>,
    pub disabled_plugins: Vec<String>,
    pub plugin_dirs: Vec<PathBuf>,
    pub plugin_allow: Vec<String>,
    pub append_prompt_file: Option<PathBuf>,
    pub nier_url: Option<String>,
    pub judge: PermissionJudge,
    pub extra_env: Vec<(String, String)>,
}

impl AdapterConfig {
    pub fn new(claude_bin: String, projects_dir: PathBuf, workers_dir: PathBuf, nier_exe: PathBuf, socket: PathBuf) -> Self {
        Self {
            claude_bin,
            projects_dir,
            workers_dir,
            nier_exe,
            socket,
            poll: Duration::from_millis(250),
            paste_delay: Duration::from_millis(120),
            ready_wait: Duration::from_secs(45),
            stop_grace: Duration::from_secs(8),
            handoff_wait: Duration::from_secs(180),
            resume_settle: Duration::from_millis(1500),
            deny_rules: Vec::new(),
            disabled_plugins: Vec::new(),
            plugin_dirs: Vec::new(),
            plugin_allow: Vec::new(),
            append_prompt_file: None,
            nier_url: None,
            judge: PermissionJudge::Nier,
            extra_env: Vec::new(),
        }
    }
}

struct WorkerRt {
    session_id: Mutex<Option<String>>,
    feed: Feed,
    discard: Option<PathBuf>,
    followed: Option<PathBuf>,
    saved: Mutex<u64>,
}

impl WorkerRt {
    fn new(session: String, discard: Option<PathBuf>, followed: Option<PathBuf>) -> Arc<Self> {
        Arc::new(Self { session_id: Mutex::new(Some(session)), feed: Feed::default(), discard, followed, saved: Mutex::new(0) })
    }
}

pub struct ClaudeCodeEngine {
    tmux: Arc<dyn TmuxRunner>,
    cfg: AdapterConfig,
    workers: Workers<WorkerRt>,
}

pub fn secret_deny_rules(secrets: &[PathBuf], home: Option<&Path>) -> Vec<String> {
    let mut rules = Vec::new();
    for path in secrets {
        let abs = path.to_string_lossy();
        rules.push(format!("Read(/{abs})"));
        rules.push(format!("Bash(*{abs}*)"));
        if let Some(rel) = home.and_then(|h| path.strip_prefix(h).ok()) {
            let rel = rel.to_string_lossy();
            rules.push(format!("Bash(*~/{rel}*)"));
            rules.push(format!("Bash(*$HOME/{rel}*)"));
        }
    }
    rules
}

fn with_plugins_off(mut settings: serde_json::Value, disabled_plugins: &[String]) -> String {
    if !disabled_plugins.is_empty() {
        settings["enabledPlugins"] = disabled_plugins.iter().map(|id| (id.clone(), serde_json::Value::Bool(false))).collect::<serde_json::Map<_, _>>().into();
    }
    settings.to_string()
}

pub const NIER_MCP_RULE: &str = "mcp__nier__*";

pub fn settings_json(nier_exe: &Path, cwd: &Path, extra_allow: &[String], deny: &[String], disabled_plugins: &[String], plugin_dirs: &[PathBuf], judge: PermissionJudge) -> String {
    let quoted = tmux::shell_quote(&nier_exe.to_string_lossy());
    let command = format!("{quoted} hook permission");
    let status = format!("{quoted} hook status");
    let handoffs = format!("/{}/handoffs/**", cwd.to_string_lossy());
    let mut allow = vec![format!("Write({handoffs})"), format!("Edit({handoffs})"), NIER_MCP_RULE.to_string()];
    allow.extend(extra_allow.iter().cloned());
    let mut settings = json!({
        "permissions": {"allow": allow, "deny": deny},
        "hooks": {"PermissionRequest": [{"matcher": judge.hook_matcher(), "hooks": [{"type": "command", "command": command, "timeout": 86400}]}]},
        "statusLine": {"type": "command", "command": status}
    });
    if !plugin_dirs.is_empty() {
        let dirs: Vec<String> = plugin_dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect();
        settings["env"] = json!({"CLAUDE_CODE_PLUGIN_DIRS": dirs.join(":")});
    }
    with_plugins_off(settings, disabled_plugins)
}

pub fn mcp_json(nier_exe: &Path) -> String {
    json!({"mcpServers": {"nier": {"type": "stdio", "command": nier_exe.to_string_lossy(), "args": ["mcp"]}}}).to_string()
}

pub fn new_session_uuid() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("os randomness");
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex::encode(b);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

pub fn ephemeral_settings_json(disabled_plugins: &[String]) -> String {
    with_plugins_off(json!({"disableAllHooks": true}), disabled_plugins)
}

pub const APPEND_PROMPT_HEADER: &str = "These rules replace the team's older sub-agent rules where they conflict.";

/// The text for `--append-system-prompt`, read afresh at each worker start so an edit applies to the next worker.
pub fn append_prompt(cfg: &AdapterConfig) -> EngineResult<Option<String>> {
    let Some(path) = &cfg.append_prompt_file else { return Ok(None) };
    let body = std::fs::read_to_string(path).map_err(|e| EngineError::Failed(format!("NIER_WORKER_APPEND_PROMPT_FILE {}: {e}", path.display())))?;
    Ok(Some(format!("{APPEND_PROMPT_HEADER}\n\n{}", body.trim())))
}

pub fn claude_command(cfg: &AdapterConfig, spec: &WorkerSpec, settings: &Path, mcp: &Path, session_id: Option<&str>, append: Option<&str>) -> Vec<String> {
    let mut command = vec![cfg.claude_bin.clone(), "--settings".into(), settings.to_string_lossy().into_owned()];
    if spec.ephemeral {
        command.extend(["--strict-mcp-config", "--tools", "", "--disable-slash-commands"].map(String::from));
    } else {
        command.extend(["--mcp-config".to_string(), mcp.to_string_lossy().into_owned()]);
    }
    command.extend(["--model".to_string(), spec.model.clone(), "--permission-mode".to_string(), spec.perm_mode.clone()]);
    if let Some(e) = &spec.effort {
        command.push("--effort".into());
        command.push(e.clone());
    }
    if let Some(text) = append {
        command.extend(["--append-system-prompt".to_string(), text.to_string()]);
    }
    for dir in &spec.extra_dirs {
        command.push("--add-dir".into());
        command.push(dir.to_string_lossy().into_owned());
    }
    if let Some(r) = &spec.resume {
        command.push("--resume".into());
        command.push(r.session.clone());
        if r.fork {
            command.push("--fork-session".into());
        }
    }
    if let Some(id) = session_id {
        command.push("--session-id".into());
        command.push(id.to_string());
    }
    command
}

/// Claude Code collapses a paste of more than three lines or 800 characters and keeps it as a `<pasted_content>` block (docs, terminal-config "Paste large content").
pub const PASTE_COLLAPSE_CHARS: usize = 800;
pub const TYPE_CHUNK_CHARS: usize = 200;

/// The person's own text that a paste would store as a `<pasted_content>` block is typed instead, so it lands as the plain words they typed; Nier's labelled text and a short line are pasted.
pub fn typed(text: &str) -> bool {
    !text.starts_with(crate::engine::APP_LABEL) && (text.contains(['\n', '\r']) || text.chars().count() > PASTE_COLLAPSE_CHARS)
}

/// The tmux calls that type `text`: each line literally in chunks, lines joined by Ctrl+J, Claude Code's newline that does not submit.
pub fn keystrokes(name: &str, text: &str) -> Vec<Vec<String>> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', crate::engine::TAB);
    let mut calls = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            calls.push(tmux::press(name, "C-j"));
        }
        let chars: Vec<char> = line.chars().collect();
        for chunk in chars.chunks(TYPE_CHUNK_CHARS) {
            calls.push(tmux::type_literal(name, &chunk.iter().collect::<String>()));
        }
    }
    calls
}

pub(crate) fn no_line_continuation(text: &str) -> std::borrow::Cow<'_, str> {
    if text.trim_end_matches([' ', '\t']).ends_with('\\') { std::borrow::Cow::Owned(format!("{} ", text.trim_end_matches([' ', '\t']))) } else { std::borrow::Cow::Borrowed(text) }
}

fn discard_session(jsonl: &Path) {
    for (path, removed) in [(jsonl.to_path_buf(), std::fs::remove_file(jsonl)), (jsonl.with_extension(""), std::fs::remove_dir_all(jsonl.with_extension("")))] {
        if let Err(e) = removed
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(error = %e, path = %path.display(), "throwaway session file not removed");
        }
    }
}

fn session_started(dir: &Path, session: &str) -> bool {
    dir.join(session).exists() || dir.join(format!("{session}.jsonl")).exists()
}

impl ClaudeCodeEngine {
    pub fn new(tmux: Arc<dyn TmuxRunner>, cfg: AdapterConfig) -> Self {
        Self { tmux, cfg, workers: Workers::default() }
    }

    async fn stop_now(&self, handle: &WorkerHandle) -> EngineResult<()> {
        self.kill(&handle.name).await?;
        let Some(rt) = self.workers.remove(&handle.name) else { return Ok(()) };
        if let Some(task) = rt.feed.take_task() {
            task.abort();
        }
        if let Some(path) = &rt.discard {
            discard_session(path);
        }
        Ok(())
    }

    fn worker_env(&self, spec: &WorkerSpec) -> Vec<(String, String)> {
        let mut env = spec.env.clone();
        env.push(("CACHE_KEEPALIVE_DISABLE".into(), "1".into()));
        env.push(("NIER_SOCKET".into(), self.cfg.socket.to_string_lossy().into_owned()));
        env.push(("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN".into(), "1".into()));
        env.push(("CLAUDE_CODE_ENABLE_TASKS".into(), "1".into()));
        env.push(("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "1".into()));
        env.push(("CLAUDE_CODE_AUTO_BACKGROUND_TIMEOUT_MS".into(), "120000".into()));
        if let Some(url) = &self.cfg.nier_url {
            env.push(("NIER_URL".into(), url.clone()));
        }
        env.extend(self.cfg.extra_env.iter().cloned());
        env
    }

    /// Resumes or forks `resume`; without it (a throwaway only), starts a new session that is discarded with the worker.
    async fn start_resumed(&self, spec: &WorkerSpec, resume: Option<&crate::engine::Resume>, dir: &Path, settings: &Path, mcp: &Path) -> EngineResult<WorkerHandle> {
        let (session, path, offset, fork) = match resume {
            Some(resume) => {
                let resumed = dir.join(format!("{}.jsonl", resume.session));
                let offset = std::fs::metadata(&resumed).map_err(|e| EngineError::Failed(format!("session file to resume: {e}")))?.len();
                match resume.fork.then(new_session_uuid) {
                    Some(id) => (id.clone(), dir.join(format!("{id}.jsonl")), 0, Some(id)),
                    None => (resume.session.clone(), resumed, offset, None),
                }
            }
            None => {
                let id = new_session_uuid();
                (id.clone(), dir.join(format!("{id}.jsonl")), 0, Some(id))
            }
        };
        let append = if spec.ephemeral { None } else { append_prompt(&self.cfg)? };
        let command = claude_command(&self.cfg, spec, settings, mcp, fork.as_deref(), append.as_deref());
        let created = self.tmux(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &self.worker_env(spec), &command), None).await?;
        if !created.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let handle = WorkerHandle { name: spec.name.clone() };
        tokio::time::sleep(self.cfg.resume_settle).await;
        if !self.alive(&handle).await {
            let _ = self.kill(&spec.name).await;
            if spec.ephemeral {
                discard_session(&path);
            }
            return Err(EngineError::StartBlocked);
        }
        let waited = std::time::Instant::now();
        loop {
            match self.input_ready(&spec.name).await {
                Ok(true) => break,
                Ok(false) => {}
                Err(e) => {
                    let _ = self.kill(&spec.name).await;
                    if spec.ephemeral {
                        discard_session(&path);
                    }
                    return Err(e);
                }
            }
            if waited.elapsed() >= self.cfg.ready_wait {
                let _ = self.kill(&spec.name).await;
                if spec.ephemeral {
                    discard_session(&path);
                    return Err(EngineError::NotReady(self.cfg.ready_wait.as_secs()));
                }
                return Err(EngineError::StartBlocked);
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
        if spec.ephemeral
            && let Some(text) = &spec.bootstrap
            && let Err(e) = self.enter_text(&spec.name, text).await
        {
            let _ = self.kill(&spec.name).await;
            discard_session(&path);
            return Err(e);
        }
        let discard = spec.ephemeral.then(|| path.clone());
        let rt = WorkerRt::new(session, discard, Some(spec.settings_dir.join(FOLLOWED)));
        self.workers.insert(&spec.name, rt.clone());
        self.spawn_tail(&rt, path, TailStart::At(offset));
        Ok(handle)
    }

    fn rt(&self, handle: &WorkerHandle) -> EngineResult<Arc<WorkerRt>> {
        self.workers.get(handle)
    }

    async fn input_ready(&self, name: &str) -> EngineResult<bool> {
        let out = self.tmux(tmux::capture(name), None).await?;
        Ok(out.success && input_box_shown(&out.stdout))
    }

    async fn tmux(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> EngineResult<tmux::TmuxOutput> {
        self.tmux.run(args, stdin).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))
    }

    async fn enter_text(&self, name: &str, text: &str) -> EngineResult<()> {
        let text = no_line_continuation(text);
        if typed(&text) {
            for call in keystrokes(name, &text) {
                if !self.tmux(call, None).await?.success {
                    return Err(EngineError::Failed("tmux send-keys failed".into()));
                }
            }
        } else {
            let buffer = format!("{name}-in");
            let loaded = self.tmux(tmux::load_buffer(&buffer), Some(text.as_bytes().to_vec())).await?;
            if !loaded.success {
                return Err(EngineError::Failed("tmux load-buffer failed".into()));
            }
            let pasted = self.tmux(tmux::paste_buffer(&buffer, name), None).await?;
            if !pasted.success {
                return Err(EngineError::Failed("tmux paste-buffer failed".into()));
            }
        }
        tokio::time::sleep(self.cfg.paste_delay).await;
        self.tmux(tmux::press(name, "Enter"), None).await?;
        Ok(())
    }

    fn spawn_tail(&self, rt: &Arc<WorkerRt>, path: PathBuf, start: TailStart) {
        super::tail::spawn(&rt.feed, path, start, self.cfg.poll);
    }
}

#[async_trait]
impl Engine for ClaudeCodeEngine {
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        std::fs::create_dir_all(&spec.settings_dir).map_err(|e| EngineError::Failed(format!("settings dir: {e}")))?;
        let settings = spec.settings_dir.join("settings.json");
        let mcp = spec.settings_dir.join("mcp.json");
        let dir = project_dir(&self.cfg.projects_dir, &spec.cwd);
        if spec.ephemeral {
            if spec.resume.as_ref().is_some_and(|r| !r.fork) {
                return Err(EngineError::Failed("a throwaway worker forks a session or starts a new one".into()));
            }
            std::fs::write(&settings, ephemeral_settings_json(&self.cfg.disabled_plugins)).map_err(|e| EngineError::Failed(e.to_string()))?;
            return self.start_resumed(&spec, spec.resume.as_ref(), &dir, &settings, &mcp).await;
        }
        std::fs::write(&settings, settings_json(&self.cfg.nier_exe, &spec.cwd, &[spec.allow_rules.as_slice(), self.cfg.plugin_allow.as_slice()].concat(), &self.cfg.deny_rules, &self.cfg.disabled_plugins, &self.cfg.plugin_dirs, self.cfg.judge)).map_err(|e| EngineError::Failed(e.to_string()))?;
        std::fs::write(&mcp, mcp_json(&self.cfg.nier_exe)).map_err(|e| EngineError::Failed(e.to_string()))?;
        if let Some(resume) = &spec.resume {
            return self.start_resumed(&spec, Some(resume), &dir, &settings, &mcp).await;
        }
        let session = new_session_uuid();
        let append = append_prompt(&self.cfg)?;
        let command = claude_command(&self.cfg, &spec, &settings, &mcp, Some(&session), append.as_deref());
        let created = self.tmux(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &self.worker_env(&spec), &command), None).await?;
        if !created.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let handle = WorkerHandle { name: spec.name.clone() };
        let waited = std::time::Instant::now();
        while !session_started(&dir, &session) && !self.input_ready(&spec.name).await? {
            if waited.elapsed() >= self.cfg.ready_wait {
                let _ = self.kill(&spec.name).await;
                return Err(EngineError::StartBlocked);
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
        let rt = WorkerRt::new(session.clone(), None, Some(spec.settings_dir.join(FOLLOWED)));
        self.workers.insert(&spec.name, rt.clone());
        let transcript = dir.join(format!("{session}.jsonl"));
        self.spawn_tail(&rt, transcript.clone(), TailStart::At(0));
        if let Some(text) = &spec.bootstrap {
            if let Err(e) = self.enter_text(&spec.name, text).await {
                let _ = self.stop(&handle).await;
                return Err(e);
            }
            let pasted = std::time::Instant::now();
            while !transcript.exists() {
                if pasted.elapsed() >= self.cfg.ready_wait {
                    let _ = self.stop(&handle).await;
                    return Err(EngineError::StartBlocked);
                }
                tokio::time::sleep(self.cfg.poll).await;
            }
        }
        Ok(handle)
    }

    async fn attach(&self, name: &str, cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        self.attach_from(name, cwd, session_id, None).await
    }

    async fn attach_from(&self, name: &str, cwd: &Path, session_id: Option<&str>, last_stored: Option<&str>) -> EngineResult<WorkerHandle> {
        let session = session_id.ok_or_else(|| EngineError::Failed("no session id to attach to".into()))?;
        let worker = name.strip_prefix(NAME_PREFIX).ok_or_else(|| EngineError::Failed(format!("{name} is not a claude code worker name")))?;
        let path = project_dir(&self.cfg.projects_dir, cwd).join(format!("{session}.jsonl"));
        let followed = self.cfg.workers_dir.join(worker).join(FOLLOWED);
        let (from, why) = {
            let (path, followed, session, last_stored) = (path.clone(), followed.clone(), session.to_string(), last_stored.map(str::to_string));
            tokio::task::spawn_blocking(move || resume_point(&path, &followed, &session, last_stored.as_deref())).await.map_err(|e| EngineError::Failed(e.to_string()))?.map_err(|e| EngineError::Failed(format!("transcript of {name}: {e}")))?
        };
        tracing::info!(target: "applog", component = "claude-code", worker, from, why, "attach position");
        let rt = WorkerRt::new(session.to_string(), None, Some(followed));
        self.workers.insert(name, rt.clone());
        self.spawn_tail(&rt, path, TailStart::CatchUp { from });
        Ok(WorkerHandle { name: name.to_string() })
    }

    async fn followed(&self, handle: &WorkerHandle, offset: u64) {
        let Ok(rt) = self.rt(handle) else { return };
        let (Some(file), Some(session)) = (&rt.followed, lock(&rt.session_id).clone()) else { return };
        let mut saved = lock(&rt.saved);
        if offset <= *saved {
            return;
        }
        let tmp = file.with_extension("tmp");
        match std::fs::write(&tmp, format!("{session} {offset}")).and_then(|()| std::fs::rename(&tmp, file)) {
            Ok(()) => *saved = offset,
            Err(e) => tracing::warn!(error = %e, file = %file.display(), "read position not saved"),
        }
    }

    async fn send(&self, handle: &WorkerHandle, text: &str) -> EngineResult<()> {
        self.rt(handle)?;
        self.enter_text(&handle.name, text).await
    }

    async fn events(&self, handle: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        self.rt(handle)?.feed.take_events()
    }

    async fn request_handoff(&self, handle: &WorkerHandle, path: &Path) -> EngineResult<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| EngineError::Failed(e.to_string()))?;
        }
        self.send(handle, &handoff_prompt(path)).await?;
        let started = std::time::Instant::now();
        while started.elapsed() < self.cfg.handoff_wait {
            if std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(());
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
        Err(EngineError::HandoffMissing)
    }

    async fn press(&self, handle: &WorkerHandle, key: Key) -> EngineResult<()> {
        self.rt(handle)?;
        match key {
            Key::Escape => {
                self.tmux(tmux::press(&handle.name, "Escape"), None).await?;
            }
            Key::CtrlB => {
                for _ in 0..CTRL_B_PRESSES {
                    self.tmux(tmux::press(&handle.name, "C-b"), None).await?;
                }
            }
            Key::Enter => {
                self.tmux(tmux::press(&handle.name, "Enter"), None).await?;
            }
            Key::ClearInput(presses) => self.tmux(tmux::press_times(&handle.name, "C-u", presses), None).await.map(|_| ())?,
            Key::PlanChoice(n) => {
                let shown = self.tmux(tmux::capture(&handle.name), None).await?;
                if !shown.success || !crate::engine::claude_code::plan::dialog_shown(&shown.stdout) {
                    return Err(EngineError::Failed("the plan dialog is not on screen".into()));
                }
                self.tmux(tmux::press(&handle.name, &n.to_string()), None).await?;
            }
        }
        Ok(())
    }

    async fn input_box(&self, handle: &WorkerHandle) -> InputBox {
        if self.rt(handle).is_err() {
            return InputBox::Hidden;
        }
        match self.tmux(tmux::capture(&handle.name), None).await {
            Ok(out) if out.success && super::ask::dialog_shown(&out.stdout) => InputBox::Dialog,
            Ok(out) if out.success => match input_box_text(&out.stdout) {
                Some(text) if text.is_empty() && activity_above_box(&out.stdout) => InputBox::Busy,
                Some(text) => InputBox::Text(text),
                None => InputBox::Hidden,
            },
            _ => InputBox::Hidden,
        }
    }

    async fn dialog_text(&self, handle: &WorkerHandle) -> EngineResult<Option<String>> {
        self.rt(handle)?;
        let out = self.tmux(tmux::capture_history(&handle.name, DIALOG_HISTORY_LINES), None).await?;
        if !out.success {
            return Err(EngineError::Failed("tmux: capture-pane failed".into()));
        }
        Ok(super::ask::dialog_shown(&out.stdout).then(|| super::ask::text_above_dialog(&out.stdout).unwrap_or_default()))
    }

    async fn stop(&self, handle: &WorkerHandle) -> EngineResult<()> {
        let throwaway = self.rt(handle).is_ok_and(|rt| rt.discard.is_some());
        if !throwaway && self.alive(handle).await {
            let _ = self.enter_text(&handle.name, "/exit").await;
            let started = std::time::Instant::now();
            while started.elapsed() < self.cfg.stop_grace && self.alive(handle).await {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        self.stop_now(handle).await
    }

    async fn alive(&self, handle: &WorkerHandle) -> bool {
        self.tmux(tmux::has_session(&handle.name), None).await.map(|o| o.success).unwrap_or(false)
    }

    async fn session_id(&self, handle: &WorkerHandle) -> Option<String> {
        lock(&self.rt(handle).ok()?.session_id).clone()
    }

    async fn context(&self, handle: &WorkerHandle, cwd: &Path) -> Option<ContextRead> {
        let session = lock(&self.rt(handle).ok()?.session_id).clone()?;
        let path = project_dir(&self.cfg.projects_dir, cwd).join(format!("{session}.jsonl"));
        tokio::task::spawn_blocking(move || super::transcript::last_main_context(&path)).await.ok()?
    }

    async fn session_read(&self, _engine: &str, session: &str, cwd: &Path) -> Option<SessionRead> {
        let path = project_dir(&self.cfg.projects_dir, cwd).join(format!("{session}.jsonl"));
        let (context, last_ts) = tokio::task::spawn_blocking(move || super::transcript::last_main_turn(&path)).await.ok()??;
        Some(SessionRead { context, last_ts })
    }

    async fn live_names(&self) -> Vec<String> {
        match self.tmux(tmux::list_sessions(), None).await {
            Ok(o) if o.success => o.stdout.lines().filter(|l| l.starts_with("nier-")).map(str::to_string).collect(),
            _ => Vec::new(),
        }
    }

    async fn kill(&self, name: &str) -> EngineResult<()> {
        let _ = self.tmux(tmux::kill_session(name), None).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn only_the_persons_text_that_a_paste_would_wrap_is_typed() {
        assert!(typed("a\nb"));
        assert!(typed("a\r\nb"));
        assert!(typed(&"x".repeat(PASTE_COLLAPSE_CHARS + 1)));
        assert!(!typed(&"é".repeat(PASTE_COLLAPSE_CHARS)));
        assert!(!typed("one line"));
        assert!(!typed(&crate::engine::from_app("a\nb")), "Nier's labelled text is pasted");
    }

    #[test]
    fn typing_enters_each_line_literally_and_joins_lines_with_ctrl_j() {
        let lit = |t: &str| tmux::type_literal("w", t);
        let j = tmux::press("w", "C-j");
        assert_eq!(keystrokes("w", "- a\tb\r\n\n/x !y"), [lit("- a    b"), j.clone(), j.clone(), lit("/x !y")]);
        assert_eq!(keystrokes("w", "a\rb"), [lit("a"), j, lit("b")]);
        let long = format!("{}漢", "é".repeat(TYPE_CHUNK_CHARS));
        assert_eq!(keystrokes("w", &long), [lit(&"é".repeat(TYPE_CHUNK_CHARS)), lit("漢")], "chunks split on characters, not bytes");
    }

    #[test]
    fn a_semicolon_at_the_end_of_a_line_or_a_chunk_survives_typing() {
        let sent = |calls: Vec<Vec<String>>| calls.into_iter().map(|c| c.last().unwrap().clone()).collect::<Vec<_>>();
        assert_eq!(sent(keystrokes("w", "loaded);\nthe agent route;\nplain\nleft;")), ["loaded)\\;", "C-j", "the agent route\\;", "C-j", "plain", "C-j", "left\\;"]);
        let split = format!("{};{}", "a".repeat(TYPE_CHUNK_CHARS - 1), "b");
        assert_eq!(sent(keystrokes("w", &split)), [format!("{}\\;", "a".repeat(TYPE_CHUNK_CHARS - 1)), "b".to_string()]);
    }

    #[test]
    fn context_window_follows_claude_code() {
        for m in ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5", "claude-opus-4-7", "claude-sonnet-5", "claude-fable-5-2", "opus", "haiku", "my-gateway-opus", "claude-opus-4-6[1m]", "claude-sonnet-4-6[1M]"] {
            assert_eq!(context_window(m, false), 1_000_000, "{m}");
        }
        for m in ["claude-opus-4-6", "claude-sonnet-4-6", "claude-haiku-4-5-20251001", "claude-opus-4-1-20250805", "claude-opus-4-20250514", "claude-3-5-sonnet-20241022"] {
            assert_eq!(context_window(m, false), 200_000, "{m}");
        }
        assert_eq!(context_window("claude-haiku-5-5", true), 200_000);
        assert_eq!(context_window("claude-opus-4-6[1m]", true), 200_000);
    }

    fn spec(extra: Vec<PathBuf>) -> WorkerSpec {
        WorkerSpec { effort: None, name: "nier-1".into(), cwd: "/t/topic".into(), model: "m".into(), perm_mode: "auto".into(), env: vec![], settings_dir: "/t/w".into(), bootstrap: None, extra_dirs: extra, allow_rules: vec![], resume: None, ephemeral: false }
    }

    fn cfg() -> AdapterConfig {
        AdapterConfig::new("claude".into(), "/p".into(), "/w".into(), "/n".into(), "/s".into())
    }

    #[test]
    fn workers_start_with_the_classic_renderer_so_the_pane_keeps_its_scrollback() {
        let engine = ClaudeCodeEngine::new(Arc::new(tmux::FakeTmux::default()), cfg());
        let env = engine.worker_env(&spec(vec![]));
        assert!(env.contains(&("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN".to_string(), "1".to_string())));
    }

    #[test]
    fn a_trailing_backslash_is_not_sent_as_a_line_continuation() {
        assert_eq!(super::no_line_continuation("its blurry\\"), "its blurry\\ ");
        assert_eq!(super::no_line_continuation("its blurry\\  "), "its blurry\\ ");
        assert_eq!(super::no_line_continuation("a\\b"), "a\\b");
        assert_eq!(super::no_line_continuation("plain"), "plain");
    }

    #[test]
    fn append_prompt_flag_is_present_only_when_the_file_is_set_and_is_read_at_each_start() {
        let dir = std::env::temp_dir().join(format!("nier-append-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("rules.md");
        std::fs::write(&file, "rule one\n").unwrap();
        let mut c = cfg();
        let (s, m) = (Path::new("/t/w/s.json"), Path::new("/t/w/m.json"));
        let unset = claude_command(&c, &spec(vec![]), s, m, None, append_prompt(&c).unwrap().as_deref());
        assert!(!unset.iter().any(|a| a == "--append-system-prompt"));
        c.append_prompt_file = Some(file.clone());
        let first = append_prompt(&c).unwrap().unwrap();
        let cmd = claude_command(&c, &spec(vec![]), s, m, None, Some(&first));
        let at = cmd.iter().position(|a| a == "--append-system-prompt").unwrap();
        assert_eq!(cmd[at + 1], format!("{APPEND_PROMPT_HEADER}\n\nrule one"));
        std::fs::write(&file, "rule two\n").unwrap();
        assert!(append_prompt(&c).unwrap().unwrap().ends_with("rule two"));
        c.append_prompt_file = Some(dir.join("missing.md"));
        assert!(append_prompt(&c).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn scratch_and_repos_dirs_are_added_after_the_stable_args() {
        let cmd = claude_command(&cfg(), &spec(vec![PathBuf::from("/t/scratch/7"), PathBuf::from("/t/repos")]), Path::new("/t/w/s.json"), Path::new("/t/w/m.json"), None, None);
        assert_eq!(
            cmd,
            ["claude", "--settings", "/t/w/s.json", "--mcp-config", "/t/w/m.json", "--model", "m", "--permission-mode", "auto", "--add-dir", "/t/scratch/7", "--add-dir", "/t/repos"]
        );
    }

    #[test]
    fn a_cold_start_names_its_session() {
        let id = new_session_uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(id.matches('-').count(), 4);
        assert_eq!(&id[14..15], "4");
        assert_ne!(id, new_session_uuid());
        let cmd = claude_command(&cfg(), &spec(vec![]), Path::new("/a"), Path::new("/b"), Some(&id), None);
        assert_eq!(cmd[cmd.len() - 2..], ["--session-id".to_string(), id]);
    }

    #[test]
    fn settings_json_has_extra_allow_rules() {
        let v: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &["Bash(ls:*)".into(), "WebFetch(domain:docs.rs)".into()], &[], &[], &[], PermissionJudge::Nier)).unwrap();
        let allow: Vec<&str> = v["permissions"]["allow"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(allow, ["Write(//t/topic/handoffs/**)", "Edit(//t/topic/handoffs/**)", "mcp__nier__*", "Bash(ls:*)", "WebFetch(domain:docs.rs)"]);
        let plain: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &[], &[], &[], &[], PermissionJudge::Nier)).unwrap();
        assert_eq!(plain["permissions"]["allow"].as_array().unwrap().len(), 3);
        let external: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &[], &[], &[], &[], PermissionJudge::External)).unwrap();
        assert_eq!(external["permissions"]["allow"][2], "mcp__nier__*");
        assert!(plain.get("enabledPlugins").is_none() && plain.get("env").is_none());
    }

    #[test]
    fn an_external_judge_leaves_tool_permissions_to_it_and_nier_keeps_only_its_question_forms() {
        let hook = |judge| {
            let v: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &[], &[], &[], &[], judge)).unwrap();
            v["hooks"]["PermissionRequest"].clone()
        };
        assert_eq!(hook(PermissionJudge::Nier), json!([{"matcher": "*", "hooks": [{"type": "command", "command": "/n hook permission", "timeout": 86400}]}]));
        assert_eq!(hook(PermissionJudge::External), json!([{"matcher": "AskUserQuestion", "hooks": [{"type": "command", "command": "/n hook permission", "timeout": 86400}]}]));
    }

    #[test]
    fn nier_secrets_are_denied_to_read_and_bash() {
        let rules = secret_deny_rules(&[PathBuf::from("/h/.local/state/nier/client-token"), PathBuf::from("/srv/gate")], Some(Path::new("/h")));
        assert_eq!(
            rules,
            ["Read(//h/.local/state/nier/client-token)", "Bash(*/h/.local/state/nier/client-token*)", "Bash(*~/.local/state/nier/client-token*)", "Bash(*$HOME/.local/state/nier/client-token*)", "Read(//srv/gate)", "Bash(*/srv/gate*)"]
        );
        let v: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &[], &rules, &[], &[], PermissionJudge::Nier)).unwrap();
        assert_eq!(v["permissions"]["deny"].as_array().unwrap().len(), 6);
    }

    #[test]
    fn a_throwaway_fork_has_no_tools_no_mcp_and_takes_its_question_after_start() {
        let mut s = spec(vec![]);
        s.ephemeral = true;
        s.bootstrap = Some("-what is my cat's name?".into());
        s.resume = Some(crate::engine::Resume { session: "old".into(), fork: true });
        let cmd = claude_command(&cfg(), &s, Path::new("/w/s.json"), Path::new("/w/m.json"), Some("new-id"), None);
        assert_eq!(
            cmd,
            ["claude", "--settings", "/w/s.json", "--strict-mcp-config", "--tools", "", "--disable-slash-commands", "--model", "m", "--permission-mode", "auto", "--resume", "old", "--fork-session", "--session-id", "new-id"]
        );
        assert!(!cmd.iter().any(|a| a == "-p" || a == "--print"));
        assert_eq!(ephemeral_settings_json(&[]), r#"{"disableAllHooks":true}"#);
        s.resume = None;
        let fresh = claude_command(&cfg(), &s, Path::new("/w/s.json"), Path::new("/w/m.json"), Some("new-id"), None);
        assert_eq!(
            fresh,
            ["claude", "--settings", "/w/s.json", "--strict-mcp-config", "--tools", "", "--disable-slash-commands", "--model", "m", "--permission-mode", "auto", "--session-id", "new-id"]
        );
    }

    #[test]
    fn disabled_plugins_are_turned_off_in_worker_and_fork_settings() {
        let off = ["passation@ccflare-conciergerie".to_string(), "cache-au-chaud@ccflare-conciergerie".to_string()];
        let v: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &[], &[], &off, &[], PermissionJudge::Nier)).unwrap();
        assert_eq!(v["enabledPlugins"], json!({"passation@ccflare-conciergerie": false, "cache-au-chaud@ccflare-conciergerie": false}));
        assert!(v["hooks"]["PermissionRequest"].is_array());
        let fork: serde_json::Value = serde_json::from_str(&ephemeral_settings_json(&off)).unwrap();
        assert_eq!(fork["enabledPlugins"]["passation@ccflare-conciergerie"], false);
        assert_eq!(fork["disableAllHooks"], true);
    }

    #[test]
    fn settings_json_loads_the_worker_plugins_next_to_the_disabled_ones() {
        let off = ["passation@ccflare-conciergerie".to_string()];
        let v: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &[], &[], &off, &[PathBuf::from("/r/mods/keepalive-fork"), PathBuf::from("/r/mods/b")], PermissionJudge::Nier)).unwrap();
        assert_eq!(v["env"]["CLAUDE_CODE_PLUGIN_DIRS"], "/r/mods/keepalive-fork:/r/mods/b");
        assert_eq!(v["enabledPlugins"], json!({"passation@ccflare-conciergerie": false}));
    }

    #[test]
    fn no_extra_dirs_means_no_flag() {
        let cmd = claude_command(&cfg(), &spec(vec![]), Path::new("/a"), Path::new("/b"), None, None);
        assert!(!cmd.iter().any(|a| a == "--add-dir"));
    }
}
