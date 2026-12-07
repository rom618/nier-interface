use super::tmux::{self, TmuxRunner};
use super::transcript::{Tailer, project_dir};
use crate::engine::{Engine, EngineError, EngineEvent, EngineEventKind, EngineResult, Key, WorkerHandle, WorkerSpec, handoff_prompt};
use async_trait::async_trait;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

pub const CTRL_B_PRESSES: usize = 1;

#[derive(Clone, Debug)]
pub struct AdapterConfig {
    pub claude_bin: String,
    pub projects_dir: PathBuf,
    pub nier_exe: PathBuf,
    pub socket: PathBuf,
    pub poll: Duration,
    pub paste_delay: Duration,
    pub ready_wait: Duration,
    pub stop_grace: Duration,
    pub handoff_wait: Duration,
    pub resume_settle: Duration,
    pub plugin_dirs: Vec<PathBuf>,
    pub plugin_allow: Vec<String>,
    pub nier_url: Option<String>,
}

impl AdapterConfig {
    pub fn new(claude_bin: String, projects_dir: PathBuf, nier_exe: PathBuf, socket: PathBuf) -> Self {
        Self {
            claude_bin,
            projects_dir,
            nier_exe,
            socket,
            poll: Duration::from_millis(250),
            paste_delay: Duration::from_millis(120),
            ready_wait: Duration::from_secs(45),
            stop_grace: Duration::from_secs(8),
            handoff_wait: Duration::from_secs(180),
            resume_settle: Duration::from_millis(1500),
            plugin_dirs: Vec::new(),
            plugin_allow: Vec::new(),
            nier_url: None,
        }
    }
}

struct WorkerRt {
    session_id: Mutex<Option<String>>,
    rx: Mutex<Option<mpsc::Receiver<EngineEvent>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

pub struct ClaudeCodeEngine {
    tmux: Arc<dyn TmuxRunner>,
    cfg: AdapterConfig,
    workers: Mutex<HashMap<String, Arc<WorkerRt>>>,
}

pub fn settings_json(nier_exe: &Path, cwd: &Path, extra_allow: &[String], plugin_dirs: &[PathBuf]) -> String {
    let quoted = tmux::shell_quote(&nier_exe.to_string_lossy());
    let command = format!("{quoted} hook permission");
    let status = format!("{quoted} hook status");
    let handoffs = format!("/{}/handoffs/**", cwd.to_string_lossy());
    let mut allow = vec![format!("Write({handoffs})"), format!("Edit({handoffs})")];
    allow.extend(extra_allow.iter().cloned());
    let mut settings = json!({
        "permissions": {"allow": allow},
        "hooks": {"PermissionRequest": [{"matcher": "*", "hooks": [{"type": "command", "command": command, "timeout": 86400}]}]},
        "statusLine": {"type": "command", "command": status}
    });
    if !plugin_dirs.is_empty() {
        let dirs: Vec<String> = plugin_dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect();
        settings["env"] = json!({"CLAUDE_CODE_PLUGIN_DIRS": dirs.join(":")});
    }
    settings.to_string()
}

pub fn mcp_json(nier_exe: &Path) -> String {
    json!({"mcpServers": {"nier": {"type": "stdio", "command": nier_exe.to_string_lossy(), "args": ["mcp"]}}}).to_string()
}

pub fn claude_command(cfg: &AdapterConfig, spec: &WorkerSpec, settings: &Path, mcp: &Path) -> Vec<String> {
    let mut command = vec![
        cfg.claude_bin.clone(),
        "--settings".into(),
        settings.to_string_lossy().into_owned(),
        "--mcp-config".into(),
        mcp.to_string_lossy().into_owned(),
        "--model".into(),
        spec.model.clone(),
        "--permission-mode".into(),
        spec.perm_mode.clone(),
    ];
    if let Some(e) = &spec.effort {
        command.push("--effort".into());
        command.push(e.clone());
    }
    for dir in &spec.extra_dirs {
        command.push("--add-dir".into());
        command.push(dir.to_string_lossy().into_owned());
    }
    if let Some(r) = &spec.resume {
        command.push("--resume".into());
        command.push(r.session.clone());
    }
    command
}

pub(crate) fn no_line_continuation(text: &str) -> std::borrow::Cow<'_, str> {
    if text.trim_end_matches([' ', '\t']).ends_with('\\') { std::borrow::Cow::Owned(format!("{} ", text.trim_end_matches([' ', '\t']))) } else { std::borrow::Cow::Borrowed(text) }
}

fn entry_names(dir: &Path) -> HashSet<String> {
    std::fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn session_of(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".jsonl").unwrap_or(name);
    (stem.len() >= 8 && stem != "memory").then(|| stem.to_string())
}

impl ClaudeCodeEngine {
    pub fn new(tmux: Arc<dyn TmuxRunner>, cfg: AdapterConfig) -> Self {
        Self { tmux, cfg, workers: Mutex::new(HashMap::new()) }
    }

    async fn stop_now(&self, handle: &WorkerHandle) -> EngineResult<()> {
        self.kill(&handle.name).await?;
        if let Some(rt) = self.workers.lock().unwrap().remove(&handle.name)
            && let Some(task) = rt.task.lock().unwrap().take()
        {
            task.abort();
        }
        Ok(())
    }

    fn worker_env(&self, spec: &WorkerSpec) -> Vec<(String, String)> {
        let mut env = spec.env.clone();
        env.push(("CACHE_KEEPALIVE_DISABLE".into(), "1".into()));
        env.push(("NIER_SOCKET".into(), self.cfg.socket.to_string_lossy().into_owned()));
        env.push(("CLAUDE_CODE_ENABLE_TASKS".into(), "1".into()));
        env.push(("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "1".into()));
        env.push(("CLAUDE_CODE_AUTO_BACKGROUND_TIMEOUT_MS".into(), "120000".into()));
        if let Some(url) = &self.cfg.nier_url {
            env.push(("NIER_URL".into(), url.clone()));
        }
        env
    }

    async fn start_resumed(&self, spec: &WorkerSpec, resume: &crate::engine::Resume, dir: &Path, settings: &Path, mcp: &Path) -> EngineResult<WorkerHandle> {
        let path = dir.join(format!("{}.jsonl", resume.session));
        let offset = std::fs::metadata(&path).map_err(|e| EngineError::Failed(format!("session file to resume: {e}")))?.len();
        let command = claude_command(&self.cfg, spec, settings, mcp);
        let created = self.tmux(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &self.worker_env(spec), &command), None).await?;
        if !created.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let handle = WorkerHandle { name: spec.name.clone() };
        tokio::time::sleep(self.cfg.resume_settle).await;
        if !self.alive(&handle).await {
            let _ = self.kill(&spec.name).await;
            return Err(EngineError::StartBlocked);
        }
        let rt = Arc::new(WorkerRt { session_id: Mutex::new(Some(resume.session.clone())), rx: Mutex::new(None), task: Mutex::new(None) });
        self.workers.lock().unwrap().insert(spec.name.clone(), rt.clone());
        self.spawn_tail(&rt, path, offset);
        Ok(handle)
    }

    fn rt(&self, handle: &WorkerHandle) -> EngineResult<Arc<WorkerRt>> {
        self.workers.lock().unwrap().get(&handle.name).cloned().ok_or_else(|| EngineError::NoWorker(handle.name.clone()))
    }

    async fn tmux(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> EngineResult<tmux::TmuxOutput> {
        self.tmux.run(args, stdin).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))
    }

    async fn paste(&self, name: &str, text: &str) -> EngineResult<()> {
        let buffer = format!("{name}-in");
        let text = no_line_continuation(text);
        let loaded = self.tmux(tmux::load_buffer(&buffer), Some(text.as_bytes().to_vec())).await?;
        if !loaded.success {
            return Err(EngineError::Failed("tmux load-buffer failed".into()));
        }
        let pasted = self.tmux(tmux::paste_buffer(&buffer, name), None).await?;
        if !pasted.success {
            return Err(EngineError::Failed("tmux paste-buffer failed".into()));
        }
        tokio::time::sleep(self.cfg.paste_delay).await;
        self.tmux(tmux::press(name, "Enter"), None).await?;
        Ok(())
    }

    fn spawn_tail(&self, rt: &Arc<WorkerRt>, path: PathBuf, offset: u64) {
        let (tx, rx) = mpsc::channel(1024);
        *rt.rx.lock().unwrap() = Some(rx);
        let poll = self.cfg.poll;
        let task = tokio::spawn(async move {
            let mut tailer = Tailer::starting_at(path, offset);
            let mut failing = false;
            loop {
                match tailer.poll() {
                    Ok(events) => {
                        failing = false;
                        for e in events {
                            if tx.send(e).await.is_err() {
                                return;
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        if !failing {
                            failing = true;
                            let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: e.to_string() })).await;
                        }
                    }
                }
                if tx.is_closed() {
                    return;
                }
                tokio::time::sleep(poll).await;
            }
        });
        *rt.task.lock().unwrap() = Some(task);
    }
}

#[async_trait]
impl Engine for ClaudeCodeEngine {
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        std::fs::create_dir_all(&spec.settings_dir).map_err(|e| EngineError::Failed(format!("settings dir: {e}")))?;
        let settings = spec.settings_dir.join("settings.json");
        let mcp = spec.settings_dir.join("mcp.json");
        std::fs::write(&settings, settings_json(&self.cfg.nier_exe, &spec.cwd, &[spec.allow_rules.as_slice(), self.cfg.plugin_allow.as_slice()].concat(), &self.cfg.plugin_dirs)).map_err(|e| EngineError::Failed(e.to_string()))?;
        std::fs::write(&mcp, mcp_json(&self.cfg.nier_exe)).map_err(|e| EngineError::Failed(e.to_string()))?;
        let dir = project_dir(&self.cfg.projects_dir, &spec.cwd);
        if let Some(resume) = &spec.resume {
            return self.start_resumed(&spec, resume, &dir, &settings, &mcp).await;
        }
        let known = entry_names(&dir);
        let command = claude_command(&self.cfg, &spec, &settings, &mcp);
        let created = self.tmux(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &self.worker_env(&spec), &command), None).await?;
        if !created.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let handle = WorkerHandle { name: spec.name.clone() };
        let waited = std::time::Instant::now();
        let session = loop {
            if let Some(id) = entry_names(&dir).difference(&known).filter_map(|n| session_of(n)).min() {
                break Some(id);
            }
            if waited.elapsed() >= self.cfg.ready_wait {
                break None;
            }
            tokio::time::sleep(self.cfg.poll).await;
        };
        let Some(session) = session else {
            let _ = self.kill(&spec.name).await;
            return Err(EngineError::StartBlocked);
        };
        let rt = Arc::new(WorkerRt { session_id: Mutex::new(Some(session.clone())), rx: Mutex::new(None), task: Mutex::new(None) });
        self.workers.lock().unwrap().insert(spec.name.clone(), rt.clone());
        self.spawn_tail(&rt, dir.join(format!("{session}.jsonl")), 0);
        if let Some(text) = &spec.bootstrap
            && let Err(e) = self.paste(&spec.name, text).await
        {
            let _ = self.stop(&handle).await;
            return Err(e);
        }
        Ok(handle)
    }

    async fn attach(&self, name: &str, cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        let session = session_id.ok_or_else(|| EngineError::Failed("no session id to attach to".into()))?;
        let path = project_dir(&self.cfg.projects_dir, cwd).join(format!("{session}.jsonl"));
        let rt = Arc::new(WorkerRt { session_id: Mutex::new(Some(session.to_string())), rx: Mutex::new(None), task: Mutex::new(None) });
        self.workers.lock().unwrap().insert(name.to_string(), rt.clone());
        self.spawn_tail(&rt, path, 0);
        Ok(WorkerHandle { name: name.to_string() })
    }

    async fn send(&self, handle: &WorkerHandle, text: &str) -> EngineResult<()> {
        self.rt(handle)?;
        self.paste(&handle.name, text).await
    }

    async fn events(&self, handle: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        self.rt(handle)?.rx.lock().unwrap().take().ok_or_else(|| EngineError::Failed("events already taken".into()))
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
        }
        Ok(())
    }

    async fn stop(&self, handle: &WorkerHandle) -> EngineResult<()> {
        if self.alive(handle).await {
            let _ = self.paste(&handle.name, "/exit").await;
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
        self.rt(handle).ok()?.session_id.lock().unwrap().clone()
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

    fn spec(extra: Vec<PathBuf>) -> WorkerSpec {
        WorkerSpec { effort: None, name: "nier-1".into(), cwd: "/t/topic".into(), model: "m".into(), perm_mode: "auto".into(), env: vec![], settings_dir: "/t/w".into(), bootstrap: None, extra_dirs: extra, allow_rules: vec![], resume: None }
    }

    fn cfg() -> AdapterConfig {
        AdapterConfig::new("claude".into(), "/p".into(), "/n".into(), "/s".into())
    }

    #[test]
    fn a_trailing_backslash_is_not_sent_as_a_line_continuation() {
        assert_eq!(super::no_line_continuation("its blurry\\"), "its blurry\\ ");
        assert_eq!(super::no_line_continuation("its blurry\\  "), "its blurry\\ ");
        assert_eq!(super::no_line_continuation("a\\b"), "a\\b");
        assert_eq!(super::no_line_continuation("plain"), "plain");
    }

    #[test]
    fn scratch_dir_is_added_after_the_stable_args() {
        let cmd = claude_command(&cfg(), &spec(vec![PathBuf::from("/t/scratch/7")]), Path::new("/t/w/s.json"), Path::new("/t/w/m.json"));
        assert_eq!(
            cmd,
            ["claude", "--settings", "/t/w/s.json", "--mcp-config", "/t/w/m.json", "--model", "m", "--permission-mode", "auto", "--add-dir", "/t/scratch/7"]
        );
    }

    #[test]
    fn settings_json_has_extra_allow_rules() {
        let v: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &["Bash(ls:*)".into(), "WebFetch(domain:docs.rs)".into()], &[])).unwrap();
        let allow: Vec<&str> = v["permissions"]["allow"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(allow, ["Write(//t/topic/handoffs/**)", "Edit(//t/topic/handoffs/**)", "Bash(ls:*)", "WebFetch(domain:docs.rs)"]);
        let plain: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &[], &[])).unwrap();
        assert_eq!(plain["permissions"]["allow"].as_array().unwrap().len(), 2);
        assert!(plain.get("env").is_none());
    }

    #[test]
    fn settings_json_loads_the_worker_plugins() {
        let v: serde_json::Value = serde_json::from_str(&settings_json(Path::new("/n"), Path::new("/t/topic"), &[], &[PathBuf::from("/r/mods/keepalive-fork"), PathBuf::from("/r/mods/b")])).unwrap();
        assert_eq!(v["env"]["CLAUDE_CODE_PLUGIN_DIRS"], "/r/mods/keepalive-fork:/r/mods/b");
    }

    #[test]
    fn no_extra_dirs_means_no_flag() {
        let cmd = claude_command(&cfg(), &spec(vec![]), Path::new("/a"), Path::new("/b"));
        assert!(!cmd.iter().any(|a| a == "--add-dir"));
    }
}
