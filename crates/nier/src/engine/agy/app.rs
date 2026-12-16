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

pub const CAPABILITIES: &[&str] = &["session_id", "resume", "compact", "models", "effort"];

pub const NAME_PREFIX: &str = "nier-agy-";

const FOLLOWED: &str = "followed";
const FIRST_ID: i64 = 3;
const INITIALIZE_ID: i64 = 1;
const START_ID: i64 = 2;
const ERR_LOG_TAIL: usize = 600;
const WORKER_ENV: [&str; 2] = ["NIER_WORKER_TOKEN", "NIER_AGENT_KEY"];

#[derive(Clone, Debug)]
pub struct AgyConfig {
    pub agy_bin: String,
    pub workers_dir: PathBuf,
    pub nier_exe: PathBuf,
    pub socket: PathBuf,
    pub poll: Duration,
    pub ready_wait: Duration,
    pub handoff_wait: Duration,
    pub context_wait: Duration,
    pub extra_env: Vec<(String, String)>,
    pub hooks_file: PathBuf,
    pub guard: Option<String>,
    pub context_command: Option<String>,
    pub append_prompt_file: Option<PathBuf>,
    pub aether: Option<(String, PathBuf)>,
}

impl AgyConfig {
    pub fn new(agy_bin: String, workers_dir: PathBuf, nier_exe: PathBuf, socket: PathBuf) -> Self {
        Self {
            agy_bin,
            workers_dir,
            nier_exe,
            socket,
            poll: Duration::from_millis(250),
            ready_wait: Duration::from_secs(30),
            handoff_wait: Duration::from_secs(180),
            context_wait: Duration::from_secs(20),
            extra_env: Vec::new(),
            hooks_file: PathBuf::from("hooks.json"),
            guard: None,
            context_command: None,
            append_prompt_file: None,
            aether: None,
        }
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
        let mut sender = self.open().map_err(|e| EngineError::Failed(format!("agy input {}: {e}", self.path.display())))?;
        sender.write_all(line.as_bytes()).await.map_err(|e| EngineError::Failed(format!("agy input {}: {e}", self.path.display())))
    }
}

struct Core {
    session_id: String,
    link: Link,
    fifo: Arc<Fifo>,
    next_id: AtomicI64,
    queued: Mutex<Vec<String>>,
}

impl Core {
    async fn call(&self, method: &'static str, label: &'static str, params: Value) -> EngineResult<()> {
        self.call_echo(method, label, params, None).await
    }

    async fn call_echo(&self, method: &'static str, label: &'static str, params: Value, echo: Option<&str>) -> EngineResult<()> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.link.methods.lock().unwrap().insert(id, label);
        if let Some(text) = echo {
            self.link.prompts.lock().unwrap().push((id, text.to_string()));
        }
        let sent = self.fifo.write(&request(id, method, params)).await;
        if sent.is_err() {
            self.link.methods.lock().unwrap().remove(&id);
            self.link.prompts.lock().unwrap().retain(|(i, _)| *i != id);
        }
        sent
    }

    async fn prompt(&self, text: &str) -> EngineResult<()> {
        let compact = text.starts_with("/compact");
        let label = if compact { wire::COMPACT } else { wire::PROMPT };
        let params = json!({"sessionId": self.session_id, "prompt": [{"type": "text", "text": text}]});
        let sent = self.call_echo("session/prompt", label, params, (!compact).then_some(text)).await;
        if sent.is_err() {
            *self.link.running.lock().unwrap() = false;
        }
        sent
    }

    async fn send(&self, text: &str) -> EngineResult<()> {
        {
            let mut running = self.link.running.lock().unwrap();
            if *running {
                self.queued.lock().unwrap().push(text.to_string());
                return Ok(());
            }
            *running = true;
        }
        self.prompt(text).await
    }

    async fn drain(&self) -> EngineResult<()> {
        let text = {
            let mut running = self.link.running.lock().unwrap();
            let mut queued = self.queued.lock().unwrap();
            if *running || queued.is_empty() {
                return Ok(());
            }
            *running = true;
            std::mem::take(&mut *queued).join("\n\n")
        };
        self.prompt(&text).await
    }
}

struct Rt {
    core: Arc<Core>,
    model: String,
    effort: Option<String>,
    rx: Mutex<Option<mpsc::Receiver<EngineEvent>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

pub struct AgyEngine {
    tmux: Arc<dyn TmuxRunner>,
    cfg: AgyConfig,
    workers: Mutex<HashMap<String, Arc<Rt>>>,
}

pub fn server_script(cfg: &AgyConfig, dir: &Path) -> String {
    let fifo = shell_quote(&dir.join("in").to_string_lossy());
    let out = shell_quote(&dir.join("out.jsonl").to_string_lossy());
    let err = shell_quote(&dir.join("err.log").to_string_lossy());
    format!(
        "mkfifo {fifo} && exec 3<>{fifo} && exec 4>&2 && exec {} acp --dangerously-skip-permissions --disable-telemetry <&3 >>{out} 2>>{err}",
        shell_quote(&cfg.agy_bin)
    )
}

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn answer(id: &Value, reply: &Value) -> Value {
    let mut v = json!({"jsonrpc": "2.0", "id": id});
    if let (Some(target), Some(extra)) = (v.as_object_mut(), reply.as_object()) {
        target.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    v
}

fn handler_runs_guard(handler: &Value, guard: &str) -> bool {
    handler.get("enabled").and_then(Value::as_bool) != Some(false)
        && handler.get("type").and_then(Value::as_str).is_none_or(|t| t == "command")
        && handler.get("command").and_then(Value::as_str) == Some(guard)
}

fn entry_runs_guard(entry: &Value, guard: &str) -> bool {
    entry.get("enabled").and_then(Value::as_bool) != Some(false)
        && matches!(entry.get("matcher").and_then(Value::as_str), Some("*") | Some(""))
        && entry.get("hooks").and_then(Value::as_array).is_some_and(|hs| hs.iter().any(|h| handler_runs_guard(h, guard)))
}

fn group_runs_guard(group: &Value, guard: &str) -> bool {
    group.get("enabled").and_then(Value::as_bool) != Some(false) && group.get("PreToolUse").and_then(Value::as_array).is_some_and(|es| es.iter().any(|e| entry_runs_guard(e, guard)))
}

pub fn check_guard(hooks_file: &Path, guard: &str) -> EngineResult<()> {
    let body = std::fs::read_to_string(hooks_file).map_err(|e| EngineError::Failed(format!("agy hooks file {} is not readable ({e}); NIER_AGY_GUARD is set, so the start is refused", hooks_file.display())))?;
    let doc: Value = serde_json::from_str(&body).map_err(|e| EngineError::Failed(format!("agy hooks file {} is not JSON ({e}); NIER_AGY_GUARD is set, so the start is refused", hooks_file.display())))?;
    let found = group_runs_guard(&doc, guard) || doc.as_object().is_some_and(|groups| groups.values().any(|g| group_runs_guard(g, guard)));
    if found {
        return Ok(());
    }
    Err(EngineError::Failed(format!("agy hooks file {} has no enabled PreToolUse hook (matcher \"*\") running {guard}; the start is refused", hooks_file.display())))
}

fn cloud_code_url(base: &str, key_path: &Path) -> EngineResult<String> {
    let key = std::fs::read_to_string(key_path).map_err(|e| EngineError::Failed(format!("aether key {}: {e}", key_path.display())))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(EngineError::Failed(format!("aether key {} is empty", key_path.display())));
    }
    Ok(format!("{}/v1/gemini/k/{key}", base.trim_end_matches('/')))
}

fn mcp_servers(cfg: &AgyConfig, env: &[(String, String)]) -> Value {
    let mut vars: Vec<Value> = WORKER_ENV.iter().filter_map(|k| env.iter().find(|(n, _)| n == k)).map(|(n, v)| json!({"name": n, "value": v})).collect();
    vars.push(json!({"name": "NIER_SOCKET", "value": cfg.socket.to_string_lossy()}));
    json!([{"name": "nier", "command": cfg.nier_exe.to_string_lossy(), "args": ["mcp"], "env": vars}])
}

impl AgyEngine {
    pub fn new(tmux: Arc<dyn TmuxRunner>, cfg: AgyConfig) -> Self {
        Self { tmux, cfg, workers: Mutex::new(HashMap::new()) }
    }

    fn rt(&self, h: &WorkerHandle) -> EngineResult<Arc<Rt>> {
        self.workers.lock().unwrap().get(&h.name).cloned().ok_or_else(|| EngineError::NoWorker(h.name.clone()))
    }

    async fn run(&self, args: Vec<String>) -> EngineResult<tmux::TmuxOutput> {
        self.tmux.run(args, None).await.map_err(|e| EngineError::Failed(format!("tmux: {e}")))
    }

    fn new_rt(&self, session_id: String, model: String, effort: Option<String>, dir: &Path) -> Arc<Rt> {
        let core = Arc::new(Core {
            session_id,
            link: Link::default(),
            fifo: Arc::new(Fifo { path: dir.join("in"), lock: tokio::sync::Mutex::new(()) }),
            next_id: AtomicI64::new(FIRST_ID),
            queued: Mutex::new(Vec::new()),
        });
        Arc::new(Rt { core, model, effort, rx: Mutex::new(None), task: Mutex::new(None) })
    }

    async fn system_prompt(&self, cwd: &Path) -> EngineResult<Option<String>> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(command) = &self.cfg.context_command {
            let words: Vec<&str> = command.split_whitespace().collect();
            let Some((program, args)) = words.split_first() else { return Err(EngineError::Failed("NIER_AGY_CONTEXT_COMMAND is empty".into())) };
            let run = tokio::process::Command::new(program).args(args).current_dir(cwd).stdin(std::process::Stdio::null()).kill_on_drop(true).output();
            let out = match tokio::time::timeout(self.cfg.context_wait, run).await {
                Ok(Ok(o)) => o,
                Ok(Err(e)) => return Err(EngineError::Failed(format!("NIER_AGY_CONTEXT_COMMAND {command}: {e}"))),
                Err(_) => return Err(EngineError::Failed(format!("NIER_AGY_CONTEXT_COMMAND {command} did not finish in {} s", self.cfg.context_wait.as_secs()))),
            };
            if !out.status.success() {
                return Err(EngineError::Failed(format!("NIER_AGY_CONTEXT_COMMAND {command} failed: {}", String::from_utf8_lossy(&out.stderr).trim())));
            }
            parts.push(String::from_utf8_lossy(&out.stdout).trim().to_string());
        }
        if let Some(path) = &self.cfg.append_prompt_file {
            let body = std::fs::read_to_string(path).map_err(|e| EngineError::Failed(format!("NIER_WORKER_APPEND_PROMPT_FILE {}: {e}", path.display())))?;
            parts.push(body.trim().to_string());
        }
        parts.retain(|p| !p.is_empty());
        Ok((!parts.is_empty()).then(|| parts.join("\n\n")))
    }

    fn spawn_tail(&self, rt: &Arc<Rt>, name: &str, dir: &Path, skip: u64) {
        let (tx, rx) = mpsc::channel(1024);
        *rt.rx.lock().unwrap() = Some(rx);
        let (poll, core) = (self.cfg.poll, rt.core.clone());
        let followed = dir.join(FOLLOWED);
        let mut tailer = Tailer::with_parser(dir.join("out.jsonl"), wire::Parser::new(core.session_id.clone(), name.to_string(), rt.model.clone(), core.link.clone()));
        let task = tokio::spawn(async move {
            let mut failing = false;
            if skip > 0 {
                if let Err(e) = tailer.skip_to(skip) {
                    let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: e.to_string() })).await;
                }
                core.link.requests.lock().unwrap().clear();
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
                let pending = std::mem::take(&mut *core.link.requests.lock().unwrap());
                for (id, reply) in pending {
                    if let Err(e) = core.fifo.write(&answer(&id, &reply)).await
                        && tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: format!("could not answer a request of agy: {e}") })).await.is_err()
                    {
                        return;
                    }
                }
                if let Err(e) = core.drain().await
                    && tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: format!("could not send the queued message: {e}") })).await.is_err()
                {
                    return;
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
        EngineError::Failed(format!("agy acp did not start: {tail}"))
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

    async fn refuse(&self, name: &str, method: &str, response: &Value) -> Option<EngineError> {
        let error = response.get("error")?;
        let _ = self.kill(name).await;
        Some(EngineError::Failed(format!("agy refused {method}: {}", error.get("message").and_then(Value::as_str).unwrap_or(""))))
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
impl Engine for AgyEngine {
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        if let Some(guard) = &self.cfg.guard {
            check_guard(&self.cfg.hooks_file, guard)?;
        }
        let append = self.system_prompt(&spec.cwd).await?;
        let mut env = spec.env.clone();
        env.push(("NIER_SOCKET".into(), self.cfg.socket.to_string_lossy().into_owned()));
        env.extend(self.cfg.extra_env.iter().cloned());
        if let Some((base, key_path)) = &self.cfg.aether {
            env.push(("CLOUD_CODE_URL".into(), cloud_code_url(base, key_path)?));
        }
        let dir = spec.settings_dir.clone();
        std::fs::create_dir_all(&dir).map_err(|e| EngineError::Failed(format!("{}: {e}", dir.display())))?;
        for file in ["in", "out.jsonl", "err.log", FOLLOWED] {
            match std::fs::remove_file(dir.join(file)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(EngineError::Failed(format!("{}: {e}", dir.join(file).display()))),
            }
        }
        let command = ["sh".to_string(), "-c".to_string(), server_script(&self.cfg, &dir)];
        if !self.run(tmux::new_session(&spec.name, &spec.cwd.to_string_lossy(), &env, &command)).await?.success {
            return Err(EngineError::Failed("tmux new-session failed".into()));
        }
        let deadline = Instant::now() + self.cfg.ready_wait;
        let fifo = self.wait_for_input(&spec.name, &dir, deadline).await?;
        let init = json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}});
        fifo.write(&request(INITIALIZE_ID, "initialize", init)).await?;
        let response = self.wait_for_response(&spec.name, &dir, INITIALIZE_ID, deadline).await?;
        if let Some(e) = self.refuse(&spec.name, "initialize", &response).await {
            return Err(e);
        }
        let servers = mcp_servers(&self.cfg, &env);
        let cwd = spec.cwd.to_string_lossy();
        let (method, params) = match &spec.resume {
            Some(r) => ("session/resume", json!({"sessionId": r.session, "cwd": cwd, "mcpServers": servers})),
            None => {
                let mut p = json!({"cwd": cwd, "mcpServers": servers});
                if let Some(text) = &append {
                    p["_meta"] = json!({"antigravity": {"systemPrompt": {"append": text}}});
                }
                ("session/new", p)
            }
        };
        fifo.write(&request(START_ID, method, params)).await?;
        let response = self.wait_for_response(&spec.name, &dir, START_ID, deadline).await?;
        if let Some(e) = self.refuse(&spec.name, method, &response).await {
            return Err(e);
        }
        let Some(session) = response.pointer("/result/sessionId").and_then(Value::as_str) else {
            let _ = self.kill(&spec.name).await;
            return Err(EngineError::Failed(format!("agy answered {method} without a session id")));
        };
        let rt = self.new_rt(session.to_string(), spec.model.clone(), spec.effort.clone(), &dir);
        self.workers.lock().unwrap().insert(spec.name.clone(), rt.clone());
        self.spawn_tail(&rt, &spec.name, &dir, 0);
        if let Some(effort) = &rt.effort {
            let params = json!({"sessionId": session, "configId": "thought_level", "value": effort});
            if let Err(e) = rt.core.call("session/set_config_option", "session/set_config_option", params).await {
                let _ = self.stop_now(&spec.name).await;
                return Err(e);
            }
        }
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
        let worker = name.strip_prefix(NAME_PREFIX).ok_or_else(|| EngineError::Failed(format!("{name} is not an agy worker name")))?;
        let dir = self.cfg.workers_dir.join(worker);
        let rt = self.new_rt(id.to_string(), String::new(), None, &dir);
        self.workers.lock().unwrap().insert(name.to_string(), rt.clone());
        let skip = std::fs::read_to_string(dir.join(FOLLOWED)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        self.spawn_tail(&rt, name, &dir, skip);
        Ok(WorkerHandle { name: name.to_string() })
    }

    async fn send(&self, h: &WorkerHandle, text: &str) -> EngineResult<()> {
        let rt = self.rt(h)?;
        if text.trim() == "/quit" {
            return Ok(());
        }
        rt.core.send(text).await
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
                if !*rt.core.link.running.lock().unwrap() {
                    return Ok(());
                }
                rt.core.fifo.write(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": rt.core.session_id}})).await
            }
            Key::CtrlB => Err(EngineError::Failed("agy has no background commands".into())),
        }
    }

    async fn stop(&self, h: &WorkerHandle) -> EngineResult<()> {
        self.stop_now(&h.name).await
    }

    async fn alive(&self, h: &WorkerHandle) -> bool {
        self.alive_name(&h.name).await
    }

    async fn session_id(&self, h: &WorkerHandle) -> Option<String> {
        self.rt(h).ok().map(|r| r.core.session_id.clone())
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

    const GUARD: &str = "/opt/guards/agy-guard.sh";

    fn hooks(dir: &Path, body: &str) -> PathBuf {
        let p = dir.join("hooks.json");
        std::fs::write(&p, body).unwrap();
        p
    }

    fn doc(handler: Value, matcher: &str) -> String {
        json!({"nier-guard": {"PreToolUse": [{"matcher": matcher, "hooks": [handler]}]}}).to_string()
    }

    #[test]
    fn script_makes_the_fifo_holds_it_open_keeps_the_pane_tty_open_and_keeps_secrets_out_of_the_command_line() {
        let cfg = AgyConfig::new("/home/dev/.local/bin/agy".into(), "/w".into(), "/nier bin/nier".into(), "/sock".into());
        let script = server_script(&cfg, Path::new("/w/7"));
        assert_eq!(
            script,
            "mkfifo /w/7/in && exec 3<>/w/7/in && exec 4>&2 && exec /home/dev/.local/bin/agy acp --dangerously-skip-permissions --disable-telemetry <&3 >>/w/7/out.jsonl 2>>/w/7/err.log"
        );
    }

    #[test]
    fn the_guard_check_accepts_the_command_under_a_star_matcher_in_any_group() {
        let dir = tempfile::tempdir().unwrap();
        let ok = hooks(dir.path(), &doc(json!({"type": "command", "command": GUARD, "timeout": 20}), "*"));
        check_guard(&ok, GUARD).unwrap();
        let empty_matcher = hooks(dir.path(), &doc(json!({"type": "command", "command": GUARD}), ""));
        check_guard(&empty_matcher, GUARD).unwrap();
        let flat = hooks(dir.path(), &json!({"PreToolUse": [{"matcher": "*", "hooks": [{"command": GUARD}]}]}).to_string());
        check_guard(&flat, GUARD).unwrap();
        let two = hooks(dir.path(), &json!({"other": {"PreToolUse": []}, "nier-guard": {"PreToolUse": [{"matcher": "x", "hooks": []}, {"matcher": "*", "hooks": [{"command": "/x"}, {"command": GUARD, "enabled": true}]}]}}).to_string());
        check_guard(&two, GUARD).unwrap();
    }

    #[test]
    fn the_guard_check_follows_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let real = hooks(dir.path(), &doc(json!({"command": GUARD}), "*"));
        let link = dir.path().join("link.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        check_guard(&link, GUARD).unwrap();
    }

    #[test]
    fn the_guard_check_refuses_a_missing_file_bad_json_a_wrong_command_a_wrong_matcher_and_a_disabled_hook() {
        let dir = tempfile::tempdir().unwrap();
        let refused = |path: &Path| match check_guard(path, GUARD) {
            Err(EngineError::Failed(m)) => m,
            other => panic!("{other:?}"),
        };
        assert!(refused(&dir.path().join("none.json")).contains("not readable"));
        assert!(refused(&hooks(dir.path(), "{not json")).contains("not JSON"));
        assert!(refused(&hooks(dir.path(), &doc(json!({"command": "/other.sh"}), "*"))).contains("no enabled PreToolUse hook"));
        assert!(refused(&hooks(dir.path(), &doc(json!({"command": GUARD}), "run_command"))).contains("no enabled PreToolUse hook"));
        assert!(refused(&hooks(dir.path(), &doc(json!({"command": GUARD, "enabled": false}), "*"))).contains("no enabled PreToolUse hook"));
        assert!(refused(&hooks(dir.path(), &doc(json!({"type": "http", "command": GUARD}), "*"))).contains("no enabled PreToolUse hook"));
        assert!(refused(&hooks(dir.path(), &json!({"g": {"enabled": false, "PreToolUse": [{"matcher": "*", "hooks": [{"command": GUARD}]}]}}).to_string())).contains("no enabled PreToolUse hook"));
        assert!(refused(&hooks(dir.path(), &json!({"g": {"PreToolUse": [{"enabled": false, "matcher": "*", "hooks": [{"command": GUARD}]}]}}).to_string())).contains("no enabled PreToolUse hook"));
        assert!(refused(&hooks(dir.path(), &json!({"g": {"PostToolUse": [{"matcher": "*", "hooks": [{"command": GUARD}]}]}}).to_string())).contains("no enabled PreToolUse hook"));
        assert!(refused(&hooks(dir.path(), "[]")).contains("no enabled PreToolUse hook"));
    }

    #[test]
    fn a_reply_becomes_a_full_json_rpc_answer() {
        let a = answer(&json!("1"), &wire::permission_reply(&json!({"options": [{"optionId": "allow", "kind": "allow_once"}]})));
        assert_eq!(a, json!({"jsonrpc": "2.0", "id": "1", "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}));
    }

    #[test]
    fn the_cloud_code_url_carries_the_key_and_a_missing_or_empty_key_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        std::fs::write(&key, "k-1\n").unwrap();
        assert_eq!(cloud_code_url("https://a.test/", &key).unwrap(), "https://a.test/v1/gemini/k/k-1");
        std::fs::write(&key, " \n").unwrap();
        assert!(cloud_code_url("https://a.test", &key).is_err());
        assert!(cloud_code_url("https://a.test", &dir.path().join("none")).is_err());
    }
}
