use super::tmux::{self, TmuxRunner};
use super::transcript::{Tailer, project_dir};
use crate::engine::{Engine, EngineError, EngineEvent, EngineEventKind, EngineResult, WorkerHandle, WorkerSpec, handoff_prompt};
use async_trait::async_trait;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Clone, Debug)]
pub struct AdapterConfig {
    pub claude_bin: String,
    pub projects_dir: PathBuf,
    pub nier_exe: PathBuf,
    pub socket: PathBuf,
    pub poll: Duration,
    pub paste_delay: Duration,
    pub ready_wait: Duration,
    pub discover_wait: Duration,
    pub stop_grace: Duration,
    pub handoff_wait: Duration,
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
            discover_wait: Duration::from_secs(300),
            stop_grace: Duration::from_secs(8),
            handoff_wait: Duration::from_secs(180),
        }
    }
}

struct WorkerRt {
    cwd: PathBuf,
    session_id: Mutex<Option<String>>,
    rx: Mutex<Option<mpsc::Receiver<EngineEvent>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

pub struct ClaudeCodeEngine {
    tmux: Arc<dyn TmuxRunner>,
    cfg: AdapterConfig,
    workers: Mutex<HashMap<String, Arc<WorkerRt>>>,
}

pub fn settings_json(nier_exe: &Path) -> String {
    let command = format!("{} hook permission", tmux::shell_quote(&nier_exe.to_string_lossy()));
    json!({"hooks": {"PermissionRequest": [{"matcher": "*", "hooks": [{"type": "command", "command": command, "timeout": 86400}]}]}}).to_string()
}

pub fn mcp_json(nier_exe: &Path) -> String {
    json!({"mcpServers": {"nier": {"type": "stdio", "command": nier_exe.to_string_lossy(), "args": ["mcp"]}}}).to_string()
}

pub fn claude_command(cfg: &AdapterConfig, spec: &WorkerSpec, settings: &Path, mcp: &Path) -> Vec<String> {
    vec![
        cfg.claude_bin.clone(),
        "--settings".into(),
        settings.to_string_lossy().into_owned(),
        "--mcp-config".into(),
        mcp.to_string_lossy().into_owned(),
        "--model".into(),
        spec.model.clone(),
        "--permission-mode".into(),
        spec.perm_mode.clone(),
    ]
}

fn jsonl_files(dir: &Path) -> HashSet<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect())
        .unwrap_or_default()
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

    fn rt(&self, handle: &WorkerHandle) -> EngineResult<Arc<WorkerRt>> {
        self.workers.lock().unwrap().get(&handle.name).cloned().ok_or_else(|| EngineError::NoWorker(handle.name.clone()))
    }

    async fn tmux(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> EngineResult<tmux::TmuxOutput> {
        self.tmux.run(args, stdin).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))
    }

    async fn paste(&self, name: &str, text: &str) -> EngineResult<()> {
        let buffer = format!("{name}-in");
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

    fn spawn_tail(&self, name: &str, rt: &Arc<WorkerRt>, known: HashSet<PathBuf>, resume: Option<PathBuf>) {
        let (tx, rx) = mpsc::channel(1024);
        *rt.rx.lock().unwrap() = Some(rx);
        let dir = project_dir(&self.cfg.projects_dir, &rt.cwd);
        let poll = self.cfg.poll;
        let discover_wait = self.cfg.discover_wait;
        let rt2 = rt.clone();
        let name = name.to_string();
        let task = tokio::spawn(async move {
            let started = std::time::Instant::now();
            let path = match resume {
                Some(p) => p,
                None => loop {
                    let fresh: Vec<PathBuf> = jsonl_files(&dir).into_iter().filter(|p| !known.contains(p)).collect();
                    if let Some(p) = fresh.into_iter().min() {
                        break p;
                    }
                    if started.elapsed() > discover_wait {
                        let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: format!("no transcript appeared for {name}") })).await;
                        return;
                    }
                    tokio::time::sleep(poll).await;
                },
            };
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                *rt2.session_id.lock().unwrap() = Some(stem.to_string());
            }
            let mut tailer = Tailer::new(path);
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
        std::fs::write(&settings, settings_json(&self.cfg.nier_exe)).map_err(|e| EngineError::Failed(e.to_string()))?;
        std::fs::write(&mcp, mcp_json(&self.cfg.nier_exe)).map_err(|e| EngineError::Failed(e.to_string()))?;
        let dir = project_dir(&self.cfg.projects_dir, &spec.cwd);
        let known = jsonl_files(&dir);
        let mut env = spec.env.clone();
        env.push(("CACHE_KEEPALIVE_DISABLE".into(), "1".into()));
        env.push(("NIER_SOCKET".into(), self.cfg.socket.to_string_lossy().into_owned()));
        let command = claude_command(&self.cfg, &spec, &settings, &mcp);
        let created = self.tmux(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &env, &command), None).await?;
        if !created.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let rt = Arc::new(WorkerRt { cwd: spec.cwd.clone(), session_id: Mutex::new(None), rx: Mutex::new(None), task: Mutex::new(None) });
        self.workers.lock().unwrap().insert(spec.name.clone(), rt.clone());
        self.spawn_tail(&spec.name, &rt, known, None);
        let waited = std::time::Instant::now();
        while waited.elapsed() < self.cfg.ready_wait && rt.session_id.lock().unwrap().is_none() {
            tokio::time::sleep(self.cfg.poll).await;
        }
        let handle = WorkerHandle { name: spec.name.clone() };
        if rt.session_id.lock().unwrap().is_none() {
            let _ = self.stop_now(&handle).await;
            return Err(EngineError::StartBlocked);
        }
        if let Some(text) = &spec.bootstrap
            && let Err(e) = self.paste(&spec.name, text).await
        {
            let _ = self.stop(&handle).await;
            return Err(e);
        }
        Ok(handle)
    }

    async fn attach(&self, name: &str, cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        let resume = session_id.map(|s| project_dir(&self.cfg.projects_dir, cwd).join(format!("{s}.jsonl")));
        let rt = Arc::new(WorkerRt { cwd: cwd.to_path_buf(), session_id: Mutex::new(session_id.map(str::to_string)), rx: Mutex::new(None), task: Mutex::new(None) });
        let known = if resume.is_some() { HashSet::new() } else { jsonl_files(&project_dir(&self.cfg.projects_dir, cwd)) };
        self.workers.lock().unwrap().insert(name.to_string(), rt.clone());
        self.spawn_tail(name, &rt, known, resume);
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

    async fn interrupt(&self, handle: &WorkerHandle) -> EngineResult<()> {
        self.rt(handle)?;
        self.tmux(tmux::press(&handle.name, "Escape"), None).await?;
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
