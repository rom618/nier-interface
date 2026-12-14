use super::wire::{self, Link};
use crate::engine::claude_code::tmux::{self, TmuxRunner, shell_quote};
use crate::engine::claude_code::transcript::Tailer;
use crate::engine::{Engine, EngineError, EngineEvent, EngineEventKind, EngineResult, Key, WorkerHandle, WorkerSpec, handoff_prompt};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::unix::pipe;
use tokio::sync::mpsc;

pub const CAPABILITIES: &[&str] = &["session_id", "resume", "compact", "models", "effort", "steer"];

pub const NAME_PREFIX: &str = "nier-codex-";

const FOLLOWED: &str = "followed";
const FIRST_ID: i64 = 3;
const INITIALIZE_ID: i64 = 1;
const START_ID: i64 = 2;
const METHOD_NOT_FOUND: i64 = -32601;
const ERR_LOG_TAIL: usize = 600;

#[derive(Clone, Debug)]
pub struct CodexConfig {
    pub codex_bin: String,
    pub workers_dir: PathBuf,
    pub nier_exe: PathBuf,
    pub socket: PathBuf,
    pub poll: Duration,
    pub ready_wait: Duration,
    pub handoff_wait: Duration,
    pub extra_env: Vec<(String, String)>,
}

impl CodexConfig {
    pub fn new(codex_bin: String, workers_dir: PathBuf, nier_exe: PathBuf, socket: PathBuf) -> Self {
        Self { codex_bin, workers_dir, nier_exe, socket, poll: Duration::from_millis(250), ready_wait: Duration::from_secs(30), handoff_wait: Duration::from_secs(180), extra_env: Vec::new() }
    }
}

struct Fifo {
    path: PathBuf,
    lock: tokio::sync::Mutex<()>,
}

impl Fifo {
    fn open(&self) -> std::io::Result<pipe::Sender> {
        pipe::OpenOptions::new().open_sender(&self.path)
    }

    async fn write(&self, message: &Value) -> EngineResult<()> {
        let mut line = message.to_string();
        line.push('\n');
        let _turn = self.lock.lock().await;
        let mut sender = self.open().map_err(|e| EngineError::Failed(format!("codex input {}: {e}", self.path.display())))?;
        sender.write_all(line.as_bytes()).await.map_err(|e| EngineError::Failed(format!("codex input {}: {e}", self.path.display())))
    }
}

struct Rt {
    session_id: String,
    model: String,
    effort: Option<String>,
    link: Link,
    fifo: Arc<Fifo>,
    next_id: AtomicI64,
    rx: Mutex<Option<mpsc::Receiver<EngineEvent>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

pub struct CodexEngine {
    tmux: Arc<dyn TmuxRunner>,
    cfg: CodexConfig,
    workers: Mutex<HashMap<String, Arc<Rt>>>,
}

fn toml_string(s: &str) -> String {
    serde_json::to_string(s).expect("a string is JSON")
}

pub fn server_script(cfg: &CodexConfig, dir: &Path) -> String {
    let fifo = shell_quote(&dir.join("in").to_string_lossy());
    let out = shell_quote(&dir.join("out.jsonl").to_string_lossy());
    let err = shell_quote(&dir.join("err.log").to_string_lossy());
    let setting = |s: String| shell_quote(&s);
    format!(
        "mkfifo {fifo} && exec 3<>{fifo} && exec 4>&2 && exec {} app-server --listen stdio:// -c {} -c {} -c {} <&3 >>{out} 2>>{err}",
        shell_quote(&cfg.codex_bin),
        setting(format!("mcp_servers.nier.command={}", toml_string(&cfg.nier_exe.to_string_lossy()))),
        setting("mcp_servers.nier.args=[\"mcp\"]".into()),
        setting("mcp_servers.nier.env_vars=[\"NIER_WORKER_TOKEN\",\"NIER_AGENT_KEY\",\"NIER_SOCKET\"]".into()),
    )
}

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({"id": id, "method": method, "params": params})
}

fn thread_params(spec: &WorkerSpec) -> Value {
    let mut params = json!({"cwd": spec.cwd.to_string_lossy(), "approvalPolicy": "never", "sandbox": "danger-full-access"});
    if !spec.model.is_empty() {
        params["model"] = json!(spec.model);
    }
    params
}

fn text_input(text: &str) -> Value {
    json!([{"type": "text", "text": text}])
}

fn error_response(id: &Value, method: &str) -> Value {
    json!({"id": id, "error": {"code": METHOD_NOT_FOUND, "message": format!("Nier runs Codex in Auto and does not answer {method}")}})
}

impl CodexEngine {
    pub fn new(tmux: Arc<dyn TmuxRunner>, cfg: CodexConfig) -> Self {
        Self { tmux, cfg, workers: Mutex::new(HashMap::new()) }
    }

    fn rt(&self, h: &WorkerHandle) -> EngineResult<Arc<Rt>> {
        self.workers.lock().unwrap().get(&h.name).cloned().ok_or_else(|| EngineError::NoWorker(h.name.clone()))
    }

    async fn run(&self, args: Vec<String>) -> EngineResult<tmux::TmuxOutput> {
        self.tmux.run(args, None).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))
    }

    fn new_rt(&self, session_id: String, model: String, effort: Option<String>, dir: &Path) -> Arc<Rt> {
        Arc::new(Rt {
            session_id,
            model,
            effort,
            link: Link::default(),
            fifo: Arc::new(Fifo { path: dir.join("in"), lock: tokio::sync::Mutex::new(()) }),
            next_id: AtomicI64::new(FIRST_ID),
            rx: Mutex::new(None),
            task: Mutex::new(None),
        })
    }

    async fn call(&self, rt: &Rt, method: &'static str, params: Value) -> EngineResult<()> {
        let id = rt.next_id.fetch_add(1, Ordering::SeqCst);
        rt.link.methods.lock().unwrap().insert(id, method);
        let sent = rt.fifo.write(&request(id, method, params)).await;
        if sent.is_err() {
            rt.link.methods.lock().unwrap().remove(&id);
        }
        sent
    }

    fn spawn_tail(&self, rt: &Arc<Rt>, name: &str, dir: &Path, skip: u64) {
        let (tx, rx) = mpsc::channel(1024);
        *rt.rx.lock().unwrap() = Some(rx);
        let (poll, fifo, link) = (self.cfg.poll, rt.fifo.clone(), rt.link.clone());
        let followed = dir.join(FOLLOWED);
        let mut tailer = Tailer::with_parser(dir.join("out.jsonl"), wire::Parser::new(rt.session_id.clone(), name.to_string(), link.clone()));
        let task = tokio::spawn(async move {
            let mut failing = false;
            if skip > 0 {
                if let Err(e) = tailer.skip_to(skip) {
                    let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: e.to_string() })).await;
                }
                link.requests.lock().unwrap().clear();
            }
            loop {
                match tailer.poll() {
                    Ok(events) => {
                        failing = false;
                        let any = !events.is_empty();
                        for e in events {
                            if tx.send(e).await.is_err() {
                                return;
                            }
                        }
                        if any {
                            let _ = std::fs::write(&followed, tailer.consumed().to_string());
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
                let pending = std::mem::take(&mut *link.requests.lock().unwrap());
                for (id, method) in pending {
                    if let Err(e) = fifo.write(&error_response(&id, &method)).await
                        && tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: format!("could not answer {method}: {e}") })).await.is_err()
                    {
                        return;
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

    async fn blocked(&self, name: &str, dir: &Path) -> EngineError {
        let _ = self.kill(name).await;
        let log = std::fs::read_to_string(dir.join("err.log")).unwrap_or_default();
        let log = log.trim();
        if log.is_empty() {
            return EngineError::StartBlocked;
        }
        let tail: String = log.chars().rev().take(ERR_LOG_TAIL).collect::<Vec<_>>().into_iter().rev().collect();
        EngineError::Failed(format!("codex app-server did not start: {tail}"))
    }

    async fn wait_for_input(&self, name: &str, dir: &Path, deadline: Instant) -> EngineResult<Arc<Fifo>> {
        let fifo = Arc::new(Fifo { path: dir.join("in"), lock: tokio::sync::Mutex::new(()) });
        loop {
            if fifo.path.exists() && fifo.open().is_ok() {
                return Ok(fifo);
            }
            if Instant::now() >= deadline {
                return Err(self.blocked(name, dir).await);
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
    }

    async fn wait_for_response(&self, name: &str, dir: &Path, id: i64, deadline: Instant) -> EngineResult<Value> {
        let out = dir.join("out.jsonl");
        loop {
            let content = std::fs::read(&out).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            for line in content.lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
                if v.get("method").is_none() && v.get("id").and_then(Value::as_i64) == Some(id) {
                    return Ok(v);
                }
            }
            if Instant::now() >= deadline || !self.alive_name(name).await {
                return Err(self.blocked(name, dir).await);
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
    }

    async fn alive_name(&self, name: &str) -> bool {
        self.run(tmux::has_session(name)).await.map(|o| o.success).unwrap_or(false)
    }

    async fn stop_now(&self, name: &str) -> EngineResult<()> {
        self.kill(name).await?;
        if let Some(rt) = self.workers.lock().unwrap().remove(name)
            && let Some(t) = rt.task.lock().unwrap().take()
        {
            t.abort();
        }
        Ok(())
    }
}

#[async_trait]
impl Engine for CodexEngine {
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        let dir = spec.settings_dir.clone();
        std::fs::create_dir_all(&dir).map_err(|e| EngineError::Failed(format!("{}: {e}", dir.display())))?;
        for file in ["in", "out.jsonl", "err.log", FOLLOWED] {
            match std::fs::remove_file(dir.join(file)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(EngineError::Failed(format!("{}: {e}", dir.join(file).display()))),
            }
        }
        let mut env = spec.env.clone();
        env.push(("NIER_SOCKET".into(), self.cfg.socket.to_string_lossy().into_owned()));
        env.extend(self.cfg.extra_env.iter().cloned());
        let command = ["sh".to_string(), "-c".to_string(), server_script(&self.cfg, &dir)];
        if !self.run(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &env, &command)).await?.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let deadline = Instant::now() + self.cfg.ready_wait;
        let fifo = self.wait_for_input(&spec.name, &dir, deadline).await?;
        let info = json!({"name": "nier", "title": "Nier", "version": env!("CARGO_PKG_VERSION")});
        fifo.write(&request(INITIALIZE_ID, "initialize", json!({"clientInfo": info, "capabilities": {"optOutNotificationMethods": wire::OPT_OUT}}))).await?;
        fifo.write(&json!({"method": "initialized"})).await?;
        let first = match &spec.resume {
            Some(r) => request(START_ID, "thread/resume", {
                let mut p = thread_params(&spec);
                p["threadId"] = json!(r.session);
                p
            }),
            None => {
                let mut p = thread_params(&spec);
                p["ephemeral"] = json!(false);
                request(START_ID, "thread/start", p)
            }
        };
        fifo.write(&first).await?;
        let response = self.wait_for_response(&spec.name, &dir, START_ID, deadline).await?;
        if let Some(error) = response.get("error") {
            let _ = self.kill(&spec.name).await;
            let method = first["method"].as_str().unwrap_or("thread/start");
            return Err(EngineError::Failed(format!("codex refused {method}: {}", error.get("message").and_then(Value::as_str).unwrap_or(""))));
        }
        let Some(session) = response.pointer("/result/thread/id").and_then(Value::as_str) else {
            let _ = self.kill(&spec.name).await;
            return Err(EngineError::Failed("codex answered thread/start without a thread id".into()));
        };
        let rt = self.new_rt(session.to_string(), spec.model.clone(), spec.effort.clone(), &dir);
        self.workers.lock().unwrap().insert(spec.name.clone(), rt.clone());
        self.spawn_tail(&rt, &spec.name, &dir, 0);
        let handle = WorkerHandle { name: spec.name.clone() };
        if let Some(text) = &spec.bootstrap
            && let Err(e) = self.send(&handle, text).await
        {
            let _ = self.stop_now(&spec.name).await;
            return Err(e);
        }
        Ok(handle)
    }

    async fn attach(&self, name: &str, _cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        let id = session_id.ok_or_else(|| EngineError::Failed("no session id to attach to".into()))?;
        let worker = name.strip_prefix(NAME_PREFIX).ok_or_else(|| EngineError::Failed(format!("{name} is not a codex worker name")))?;
        let dir = self.cfg.workers_dir.join(worker);
        let rt = self.new_rt(id.to_string(), String::new(), None, &dir);
        self.workers.lock().unwrap().insert(name.to_string(), rt.clone());
        let skip = std::fs::read_to_string(dir.join(FOLLOWED)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        self.spawn_tail(&rt, name, &dir, skip);
        Ok(WorkerHandle { name: name.to_string() })
    }

    async fn send(&self, h: &WorkerHandle, text: &str) -> EngineResult<()> {
        let rt = self.rt(h)?;
        let thread = json!(rt.session_id);
        if text.starts_with("/compact") {
            return self.call(&rt, "thread/compact/start", json!({"threadId": thread})).await;
        }
        if text.trim() == "/quit" {
            return Ok(());
        }
        let turn = rt.link.turn.lock().unwrap().clone();
        match turn {
            Some(turn) => self.call(&rt, "turn/steer", json!({"threadId": thread, "expectedTurnId": turn, "input": text_input(text)})).await,
            None => {
                let mut params = json!({"threadId": thread, "input": text_input(text)});
                if !rt.model.is_empty() {
                    params["model"] = json!(rt.model);
                }
                if let Some(effort) = &rt.effort {
                    params["effort"] = json!(effort);
                }
                self.call(&rt, "turn/start", params).await
            }
        }
    }

    async fn events(&self, h: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        self.rt(h)?.rx.lock().unwrap().take().ok_or_else(|| EngineError::Failed("events already taken".into()))
    }

    async fn request_handoff(&self, h: &WorkerHandle, path: &Path) -> EngineResult<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| EngineError::Failed(e.to_string()))?;
        }
        self.send(h, &handoff_prompt(path)).await?;
        let started = Instant::now();
        while started.elapsed() < self.cfg.handoff_wait {
            if std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
                return Ok(());
            }
            tokio::time::sleep(self.cfg.poll).await;
        }
        Err(EngineError::HandoffMissing)
    }

    async fn press(&self, h: &WorkerHandle, key: Key) -> EngineResult<()> {
        let rt = self.rt(h)?;
        match key {
            Key::Escape => {
                let turn = rt.link.turn.lock().unwrap().clone();
                match turn {
                    Some(turn) => self.call(&rt, "turn/interrupt", json!({"threadId": rt.session_id, "turnId": turn})).await,
                    None => Ok(()),
                }
            }
            Key::CtrlB => Err(EngineError::Failed("codex has no background commands".into())),
        }
    }

    async fn stop(&self, h: &WorkerHandle) -> EngineResult<()> {
        self.stop_now(&h.name).await
    }

    async fn alive(&self, h: &WorkerHandle) -> bool {
        self.alive_name(&h.name).await
    }

    async fn session_id(&self, h: &WorkerHandle) -> Option<String> {
        self.rt(h).ok().map(|r| r.session_id.clone())
    }

    async fn live_names(&self) -> Vec<String> {
        match self.run(tmux::list_sessions()).await {
            Ok(o) if o.success => o.stdout.lines().filter(|l| l.starts_with("nier-")).map(str::to_string).collect(),
            _ => Vec::new(),
        }
    }

    async fn kill(&self, name: &str) -> EngineResult<()> {
        self.run(tmux::kill_session(name)).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_makes_the_fifo_holds_it_open_keeps_the_pane_tty_open_and_keeps_secrets_out_of_the_command_line() {
        let cfg = CodexConfig::new("/home/dev/.local/bin/codex".into(), "/w".into(), "/opt/nier bin/nier".into(), "/sock".into());
        let script = server_script(&cfg, Path::new("/w/7"));
        assert!(script.starts_with("mkfifo /w/7/in && exec 3<>/w/7/in && exec 4>&2 && exec /home/dev/.local/bin/codex app-server --listen stdio:// "), "{script}");
        assert!(script.contains(r#"-c 'mcp_servers.nier.command="/opt/nier bin/nier"'"#), "{script}");
        assert!(script.contains(r#"-c 'mcp_servers.nier.args=["mcp"]'"#), "{script}");
        assert!(script.contains(r#"-c 'mcp_servers.nier.env_vars=["NIER_WORKER_TOKEN","NIER_AGENT_KEY","NIER_SOCKET"]'"#), "{script}");
        assert!(script.ends_with("<&3 >>/w/7/out.jsonl 2>>/w/7/err.log"), "{script}");
        assert!(!script.contains("tok"));
    }

    #[test]
    fn server_requests_are_answered_with_method_not_found() {
        let e = error_response(&json!("abc"), "item/tool/requestUserInput");
        assert_eq!(e, json!({"id": "abc", "error": {"code": -32601, "message": "Nier runs Codex in Auto and does not answer item/tool/requestUserInput"}}));
    }
}
