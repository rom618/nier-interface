pub mod transcript;

use crate::engine::claude_code::tmux::{self, TmuxRunner};
use crate::engine::claude_code::transcript::Tailer;
use crate::engine::{Engine, EngineError, EngineEvent, EngineEventKind, EngineResult, Key, WorkerHandle, WorkerSpec, handoff_prompt};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use transcript::{PiParser, session_dir, session_file};

pub const CAPABILITIES: &[&str] = &["session_id", "models", "effort", "steer"];

#[derive(Clone, Debug)]
pub struct PiConfig {
    pub pi_bin: String,
    pub sessions_root: PathBuf,
    pub nier_exe: PathBuf,
    pub socket: PathBuf,
    pub poll: Duration,
    pub paste_delay: Duration,
    pub ready_wait: Duration,
    pub settle: Duration,
    pub stop_grace: Duration,
    pub handoff_wait: Duration,
    pub retry_wait: Duration,
    pub extra_env: Vec<(String, String)>,
}

impl PiConfig {
    pub fn new(pi_bin: String, sessions_root: PathBuf, nier_exe: PathBuf, socket: PathBuf) -> Self {
        Self {
            pi_bin,
            sessions_root,
            nier_exe,
            socket,
            poll: Duration::from_millis(250),
            paste_delay: Duration::from_millis(120),
            ready_wait: Duration::from_secs(30),
            settle: Duration::from_secs(4),
            stop_grace: Duration::from_secs(8),
            handoff_wait: Duration::from_secs(180),
            retry_wait: Duration::from_secs(10),
            extra_env: Vec::new(),
        }
    }
}

struct Rt {
    session_id: String,
    rx: Mutex<Option<mpsc::Receiver<EngineEvent>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

pub struct PiEngine {
    tmux: Arc<dyn TmuxRunner>,
    cfg: PiConfig,
    workers: Mutex<std::collections::HashMap<String, Arc<Rt>>>,
}

pub fn mcp_config(existing: Option<&str>, nier_exe: &Path) -> Result<String, String> {
    let mut root: Value = match existing {
        Some(text) => serde_json::from_str::<Value>(text).ok().filter(Value::is_object).ok_or_else(|| "is not a JSON object".to_string())?,
        None => json!({}),
    };
    if !root.get("mcpServers").is_some_and(Value::is_object) {
        root["mcpServers"] = json!({});
    }
    root["mcpServers"]["nier"] = json!({
        "command": nier_exe.to_string_lossy(),
        "args": ["mcp"],
        "env": {"NIER_WORKER_TOKEN": "${NIER_WORKER_TOKEN}", "NIER_SOCKET": "${NIER_SOCKET}"}
    });
    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
}

pub fn pi_command(cfg: &PiConfig, session_id: &str, model: &str, effort: Option<&str>) -> Vec<String> {
    let mut cmd = vec![cfg.pi_bin.clone(), "--session-id".into(), session_id.into(), "--approve".into()];
    if !model.is_empty() {
        cmd.push("--model".into());
        cmd.push(model.into());
    }
    if let Some(e) = effort {
        cmd.push("--thinking".into());
        cmd.push(e.into());
    }
    cmd
}

fn new_session_id() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("os randomness");
    format!("nier{}", hex::encode(b))
}

impl PiEngine {
    pub fn new(tmux: Arc<dyn TmuxRunner>, cfg: PiConfig) -> Self {
        Self { tmux, cfg, workers: Mutex::new(std::collections::HashMap::new()) }
    }

    fn rt(&self, h: &WorkerHandle) -> EngineResult<Arc<Rt>> {
        self.workers.lock().unwrap().get(&h.name).cloned().ok_or_else(|| EngineError::NoWorker(h.name.clone()))
    }

    async fn run(&self, args: Vec<String>, stdin: Option<Vec<u8>>) -> EngineResult<tmux::TmuxOutput> {
        self.tmux.run(args, stdin).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))
    }

    async fn paste(&self, name: &str, text: &str) -> EngineResult<()> {
        let buffer = format!("{name}-in");
        if !self.run(tmux::load_buffer(&buffer), Some(text.as_bytes().to_vec())).await?.success {
            return Err(EngineError::Failed("tmux load-buffer failed".into()));
        }
        if !self.run(tmux::paste_buffer(&buffer, name), None).await?.success {
            return Err(EngineError::Failed("tmux paste-buffer failed".into()));
        }
        tokio::time::sleep(self.cfg.paste_delay).await;
        self.run(tmux::press(name, "Enter"), None).await?;
        Ok(())
    }

    fn spawn_tail(&self, rt: &Arc<Rt>, dir: PathBuf) {
        let (tx, rx) = mpsc::channel(1024);
        *rt.rx.lock().unwrap() = Some(rx);
        let (poll, retry_wait, id) = (self.cfg.poll, self.cfg.retry_wait, rt.session_id.clone());
        let task = tokio::spawn(async move {
            let path = loop {
                if let Some(p) = session_file(&dir, &id) {
                    break p;
                }
                if tx.is_closed() {
                    return;
                }
                tokio::time::sleep(poll).await;
            };
            let mut tailer = Tailer::with_parser(path, PiParser::new());
            let mut failing = false;
            let mut quiet_since = std::time::Instant::now();
            loop {
                match tailer.poll() {
                    Ok(mut events) => {
                        failing = false;
                        if !events.is_empty() {
                            quiet_since = std::time::Instant::now();
                        } else if quiet_since.elapsed() >= retry_wait {
                            events = tailer.settle();
                        }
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

    async fn stop_now(&self, h: &WorkerHandle) -> EngineResult<()> {
        self.kill(&h.name).await?;
        if let Some(rt) = self.workers.lock().unwrap().remove(&h.name)
            && let Some(t) = rt.task.lock().unwrap().take()
        {
            t.abort();
        }
        Ok(())
    }
}

#[async_trait]
impl Engine for PiEngine {
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        let mcp_dir = spec.cwd.join(".pi");
        std::fs::create_dir_all(&mcp_dir).map_err(|e| EngineError::Failed(format!(".pi dir: {e}")))?;
        let mcp_path = mcp_dir.join("mcp.json");
        let existing = match std::fs::read_to_string(&mcp_path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(EngineError::Failed(format!("{}: {e}", mcp_path.display()))),
        };
        let config = mcp_config(existing.as_deref(), &self.cfg.nier_exe).map_err(|e| EngineError::Failed(format!("{} {e}; Nier does not overwrite it, fix or remove it", mcp_path.display())))?;
        std::fs::write(&mcp_path, config).map_err(|e| EngineError::Failed(e.to_string()))?;
        let dir = session_dir(&self.cfg.sessions_root, &spec.cwd);
        let existed = dir.is_dir();
        let session_id = new_session_id();
        let mut env = spec.env.clone();
        env.push(("NIER_SOCKET".into(), self.cfg.socket.to_string_lossy().into_owned()));
        env.extend(self.cfg.extra_env.iter().cloned());
        let created = self.run(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &env, &pi_command(&self.cfg, &session_id, &spec.model, spec.effort.as_deref())), None).await?;
        if !created.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let handle = WorkerHandle { name: spec.name.clone() };
        let waited = std::time::Instant::now();
        let ready = if existed {
            tokio::time::sleep(self.cfg.settle).await;
            self.alive(&handle).await
        } else {
            loop {
                if dir.is_dir() {
                    break true;
                }
                if waited.elapsed() >= self.cfg.ready_wait {
                    break false;
                }
                tokio::time::sleep(self.cfg.poll).await;
            }
        };
        if !ready {
            let _ = self.kill(&spec.name).await;
            return Err(EngineError::StartBlocked);
        }
        let rt = Arc::new(Rt { session_id, rx: Mutex::new(None), task: Mutex::new(None) });
        self.workers.lock().unwrap().insert(spec.name.clone(), rt.clone());
        self.spawn_tail(&rt, dir);
        if let Some(text) = &spec.bootstrap
            && let Err(e) = self.paste(&spec.name, text).await
        {
            let _ = self.stop_now(&handle).await;
            return Err(e);
        }
        Ok(handle)
    }

    async fn attach(&self, name: &str, cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        let id = session_id.ok_or_else(|| EngineError::Failed("no session id to attach to".into()))?;
        let rt = Arc::new(Rt { session_id: id.to_string(), rx: Mutex::new(None), task: Mutex::new(None) });
        self.workers.lock().unwrap().insert(name.to_string(), rt.clone());
        self.spawn_tail(&rt, session_dir(&self.cfg.sessions_root, cwd));
        Ok(WorkerHandle { name: name.to_string() })
    }

    async fn send(&self, h: &WorkerHandle, text: &str) -> EngineResult<()> {
        self.rt(h)?;
        self.paste(&h.name, text).await
    }

    async fn events(&self, h: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        self.rt(h)?.rx.lock().unwrap().take().ok_or_else(|| EngineError::Failed("events already taken".into()))
    }

    async fn request_handoff(&self, h: &WorkerHandle, path: &Path) -> EngineResult<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| EngineError::Failed(e.to_string()))?;
        }
        self.send(h, &handoff_prompt(path)).await?;
        let started = std::time::Instant::now();
        while started.elapsed() < self.cfg.handoff_wait {
            if std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(());
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
        Err(EngineError::HandoffMissing)
    }

    async fn press(&self, h: &WorkerHandle, key: Key) -> EngineResult<()> {
        self.rt(h)?;
        match key {
            Key::Escape => {
                self.run(tmux::press(&h.name, "Escape"), None).await?;
                Ok(())
            }
            Key::CtrlB => Err(EngineError::Failed("pi has no background commands".into())),
        }
    }

    async fn stop(&self, h: &WorkerHandle) -> EngineResult<()> {
        if self.alive(h).await {
            let _ = self.paste(&h.name, "/quit").await;
            let started = std::time::Instant::now();
            while started.elapsed() < self.cfg.stop_grace && self.alive(h).await {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        self.stop_now(h).await
    }

    async fn alive(&self, h: &WorkerHandle) -> bool {
        self.run(tmux::has_session(&h.name), None).await.map(|o| o.success).unwrap_or(false)
    }

    async fn session_id(&self, h: &WorkerHandle) -> Option<String> {
        self.rt(h).ok().map(|r| r.session_id.clone())
    }

    async fn live_names(&self) -> Vec<String> {
        match self.run(tmux::list_sessions(), None).await {
            Ok(o) if o.success => o.stdout.lines().filter(|l| l.starts_with("nier-")).map(str::to_string).collect(),
            _ => Vec::new(),
        }
    }

    async fn kill(&self, name: &str) -> EngineResult<()> {
        let _ = self.run(tmux::kill_session(name), None).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_config_adds_nier_and_keeps_other_servers() {
        let existing = r#"{"mcpServers": {"docs": {"url": "https://x"}}, "other": 1}"#;
        let out: Value = serde_json::from_str(&mcp_config(Some(existing), Path::new("/bin/nier")).unwrap()).unwrap();
        assert_eq!(out["mcpServers"]["docs"]["url"], "https://x");
        assert_eq!(out["other"], 1);
        assert_eq!(out["mcpServers"]["nier"]["command"], "/bin/nier");
        assert_eq!(out["mcpServers"]["nier"]["env"]["NIER_WORKER_TOKEN"], "${NIER_WORKER_TOKEN}");
        let fresh: Value = serde_json::from_str(&mcp_config(None, Path::new("/bin/nier")).unwrap()).unwrap();
        assert!(fresh["mcpServers"]["nier"].is_object());
        assert!(mcp_config(Some("not json"), Path::new("/bin/nier")).is_err());
        assert!(mcp_config(Some("[1]"), Path::new("/bin/nier")).is_err());
    }

    #[test]
    fn command_has_session_id_approve_and_optional_model() {
        let cfg = PiConfig::new("pi".into(), "/s".into(), "/n".into(), "/sock".into());
        assert_eq!(pi_command(&cfg, "nier1", "", None), ["pi", "--session-id", "nier1", "--approve"]);
        assert_eq!(pi_command(&cfg, "nier1", "ccflare-codex/astra", Some("high")), ["pi", "--session-id", "nier1", "--approve", "--model", "ccflare-codex/astra", "--thinking", "high"]);
        assert_eq!(new_session_id().len(), 20);
    }
}
