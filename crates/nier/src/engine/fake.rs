use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

struct FakeWorker {
    alive: bool,
    tx: mpsc::Sender<EngineEvent>,
    rx: Option<mpsc::Receiver<EngineEvent>>,
    sent: Vec<String>,
    started_with: WorkerSpec,
    pressed: Vec<Key>,
}

#[derive(Default)]
pub struct FakeEngine {
    workers: Mutex<HashMap<String, FakeWorker>>,
    counter: AtomicU64,
    silent: std::sync::atomic::AtomicBool,
    no_echo: std::sync::atomic::AtomicBool,
    no_handoff: std::sync::atomic::AtomicBool,
    handoff_delay_ms: AtomicU64,
    block_start: std::sync::atomic::AtomicBool,
    not_ready: std::sync::atomic::AtomicBool,
    start_delay_ms: AtomicU64,
    hold_start: std::sync::atomic::AtomicBool,
    hold_turn_end: std::sync::atomic::AtomicBool,
    contexts: Mutex<HashMap<String, ContextRead>>,
    context_reads: AtomicU64,
    session_reads: Mutex<HashMap<String, SessionRead>>,
    boxes: Arc<Mutex<HashMap<String, InputBox>>>,
    dialog_texts: Mutex<HashMap<String, String>>,
    activity: Mutex<HashSet<String>>,
    clear_ignored: std::sync::atomic::AtomicBool,
    escape_ignored: std::sync::atomic::AtomicBool,
    clear_delay_ms: AtomicU64,
    saved_positions: Mutex<HashMap<String, Vec<u64>>>,
    attach_fails: Mutex<HashSet<String>>,
}

impl FakeEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_input_box(&self, name: &str, text: InputBox) {
        self.boxes.lock().unwrap().insert(name.to_string(), text);
    }

    pub fn set_dialog_text(&self, name: &str, text: &str) {
        self.dialog_texts.lock().unwrap().insert(name.to_string(), text.to_string());
    }

    pub fn set_escape_ignored(&self, ignored: bool) {
        self.escape_ignored.store(ignored, Ordering::SeqCst);
    }

    pub fn set_clear_ignored(&self, ignored: bool) {
        self.clear_ignored.store(ignored, Ordering::SeqCst);
    }

    pub fn set_clear_delay_ms(&self, ms: u64) {
        self.clear_delay_ms.store(ms, Ordering::SeqCst);
    }

    pub fn set_activity_shown(&self, name: &str, shown: bool) {
        let mut set = self.activity.lock().unwrap();
        if shown {
            set.insert(name.to_string());
        } else {
            set.remove(name);
        }
    }

    pub fn fail_attach(&self, name: &str) {
        self.attach_fails.lock().unwrap().insert(name.to_string());
    }

    pub fn saved_positions(&self, name: &str) -> Vec<u64> {
        self.saved_positions.lock().unwrap().get(name).cloned().unwrap_or_default()
    }

    pub fn context_reads(&self) -> u64 {
        self.context_reads.load(Ordering::SeqCst)
    }

    pub fn set_context(&self, name: &str, model: &str, tokens: i64) {
        self.contexts.lock().unwrap().insert(name.to_string(), ContextRead { model: model.to_string(), tokens });
    }

    pub fn set_session_read(&self, session: &str, model: &str, tokens: i64, last_ts: Option<i64>) {
        self.session_reads.lock().unwrap().insert(session.to_string(), SessionRead { context: ContextRead { model: model.to_string(), tokens }, last_ts });
    }

    pub fn set_no_echo(&self, no_echo: bool) {
        self.no_echo.store(no_echo, Ordering::SeqCst);
    }

    pub fn set_silent(&self, silent: bool) {
        self.silent.store(silent, Ordering::SeqCst);
    }

    pub fn set_no_handoff(&self, v: bool) {
        self.no_handoff.store(v, Ordering::SeqCst);
    }

    pub fn set_handoff_delay_ms(&self, ms: u64) {
        self.handoff_delay_ms.store(ms, Ordering::SeqCst);
    }

    pub fn set_block_start(&self, v: bool) {
        self.block_start.store(v, Ordering::SeqCst);
    }

    pub fn set_not_ready(&self, v: bool) {
        self.not_ready.store(v, Ordering::SeqCst);
    }

    pub fn set_hold_turn_end(&self, v: bool) {
        self.hold_turn_end.store(v, Ordering::SeqCst);
    }

    pub fn set_start_delay(&self, delay: std::time::Duration) {
        self.start_delay_ms.store(delay.as_millis() as u64, Ordering::SeqCst);
    }

    pub fn set_hold_start(&self, v: bool) {
        self.hold_start.store(v, Ordering::SeqCst);
    }

    fn next_uuid(&self) -> String {
        format!("fake-{}", self.counter.fetch_add(1, Ordering::SeqCst))
    }

    pub fn sent(&self, name: &str) -> Vec<String> {
        self.workers.lock().unwrap().get(name).map(|w| w.sent.clone()).unwrap_or_default()
    }

    pub fn pressed(&self, name: &str) -> Vec<Key> {
        self.workers.lock().unwrap().get(name).map(|w| w.pressed.clone()).unwrap_or_default()
    }

    pub fn spec(&self, name: &str) -> Option<WorkerSpec> {
        self.workers.lock().unwrap().get(name).map(|w| w.started_with.clone())
    }

    pub fn die(&self, name: &str) {
        if let Some(w) = self.workers.lock().unwrap().get_mut(name) {
            w.alive = false;
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.workers.lock().unwrap().keys().cloned().collect()
    }

    pub fn push(&self, name: &str, kind: EngineEventKind) {
        let uuid = self.next_uuid();
        let tx = self.workers.lock().unwrap().get(name).map(|w| w.tx.clone());
        if let Some(tx) = tx {
            let _ = tx.try_send(EngineEvent::new(uuid, kind));
        }
    }

    fn reply(&self, name: &str, text: &str) {
        let echoed = if text.len() > 1000 && text.contains('\n') {
            crate::engine::claude_code::transcript::unwrap_pasted(&format!("<pasted_content id=\"fake\">\n{text}\n</pasted_content id=\"fake\">"))
        } else {
            text.to_string()
        };
        self.push(name, EngineEventKind::UserText { text: echoed });
        if self.silent.load(Ordering::SeqCst) {
            if crate::engine::is_internal(text) && !self.hold_turn_end.load(Ordering::SeqCst) {
                self.push(name, EngineEventKind::TurnEnd);
            }
            return;
        }
        let answer = if crate::engine::is_internal(text) { "ok".to_string() } else { format!("echo: {text}") };
        let message_id = self.next_uuid();
        self.push(name, EngineEventKind::AssistantText { text: answer, message_id: Some(message_id.clone()), stop_reason: Some("end_turn".into()) });
        self.push(name, EngineEventKind::Usage { model: "fake".into(), input: 10, cache_write: 0, cache_read: 5, output: 3, message_id });
        if !(crate::engine::is_internal(text) && self.hold_turn_end.load(Ordering::SeqCst)) {
            self.push(name, EngineEventKind::TurnEnd);
        }
    }
}

#[async_trait]
impl Engine for FakeEngine {
    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        let delay = self.start_delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        while self.hold_start.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        if self.block_start.load(Ordering::SeqCst) {
            return Err(EngineError::StartBlocked);
        }
        if self.not_ready.load(Ordering::SeqCst) {
            return Err(EngineError::NotReady(45));
        }
        let (tx, rx) = mpsc::channel(256);
        let name = spec.name.clone();
        let bootstrap = spec.bootstrap.clone();
        self.workers.lock().unwrap().insert(name.clone(), FakeWorker { alive: true, tx, rx: Some(rx), sent: Vec::new(), started_with: spec, pressed: Vec::new() });
        if let Some(text) = bootstrap {
            self.workers.lock().unwrap().get_mut(&name).unwrap().sent.push(text.clone());
            self.reply(&name, &text);
        }
        Ok(WorkerHandle { name })
    }

    async fn attach(&self, name: &str, _cwd: &Path, _session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        if self.attach_fails.lock().unwrap().contains(name) {
            return Err(EngineError::Failed(format!("transcript of {name}: unreadable")));
        }
        let mut workers = self.workers.lock().unwrap();
        let w = workers.get_mut(name).filter(|w| w.alive).ok_or_else(|| EngineError::NoWorker(name.into()))?;
        let (tx, rx) = mpsc::channel(256);
        w.tx = tx;
        w.rx = Some(rx);
        Ok(WorkerHandle { name: name.into() })
    }

    async fn followed(&self, handle: &WorkerHandle, offset: u64) {
        self.saved_positions.lock().unwrap().entry(handle.name.clone()).or_default().push(offset);
    }

    async fn send(&self, handle: &WorkerHandle, text: &str) -> EngineResult<()> {
        {
            let mut workers = self.workers.lock().unwrap();
            let w = workers.get_mut(&handle.name).filter(|w| w.alive).ok_or_else(|| EngineError::NoWorker(handle.name.clone()))?;
            w.sent.push(text.to_string());
        }
        if text == "/compact" || text.starts_with("/compact ") {
            self.push(&handle.name, EngineEventKind::Compacted);
            return Ok(());
        }
        if self.no_echo.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.reply(&handle.name, text);
        Ok(())
    }

    async fn events(&self, handle: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        let mut workers = self.workers.lock().unwrap();
        let w = workers.get_mut(&handle.name).ok_or_else(|| EngineError::NoWorker(handle.name.clone()))?;
        w.rx.take().ok_or_else(|| EngineError::Failed("events already taken".into()))
    }

    async fn request_handoff(&self, handle: &WorkerHandle, path: &Path) -> EngineResult<()> {
        let prompt = handoff_prompt(path);
        self.send(handle, &prompt).await?;
        let delay = self.handoff_delay_ms.load(Ordering::SeqCst);
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        if self.no_handoff.load(Ordering::SeqCst) {
            return Err(EngineError::HandoffMissing);
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::write(path, "handoff: fake conversation state\n").map_err(|e| EngineError::Failed(e.to_string()))
    }

    async fn press(&self, handle: &WorkerHandle, key: Key) -> EngineResult<()> {
        let mut workers = self.workers.lock().unwrap();
        let w = workers.get_mut(&handle.name).ok_or_else(|| EngineError::NoWorker(handle.name.clone()))?;
        w.pressed.push(key);
        drop(workers);
        if key == Key::Escape && !self.escape_ignored.load(Ordering::SeqCst) && self.boxes.lock().unwrap().get(&handle.name) == Some(&InputBox::Dialog) {
            self.set_input_box(&handle.name, InputBox::Text(String::new()));
        }
        if matches!(key, Key::ClearInput(_)) && !self.clear_ignored.load(Ordering::SeqCst) {
            let delay = self.clear_delay_ms.load(Ordering::SeqCst);
            if delay == 0 {
                self.set_input_box(&handle.name, InputBox::Text(String::new()));
            } else {
                let (boxes, name) = (self.boxes.clone(), handle.name.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    boxes.lock().unwrap().insert(name, InputBox::Text(String::new()));
                });
            }
        }
        Ok(())
    }

    async fn input_box(&self, handle: &WorkerHandle) -> InputBox {
        let read = self.boxes.lock().unwrap().get(&handle.name).cloned().unwrap_or(InputBox::Unreadable);
        if read == InputBox::Text(String::new()) && self.activity.lock().unwrap().contains(&handle.name) {
            return InputBox::Busy;
        }
        read
    }

    async fn dialog_text(&self, handle: &WorkerHandle) -> EngineResult<Option<String>> {
        let shown = self.boxes.lock().unwrap().get(&handle.name) == Some(&InputBox::Dialog);
        Ok(shown.then(|| self.dialog_texts.lock().unwrap().get(&handle.name).cloned().unwrap_or_default()))
    }

    async fn stop(&self, handle: &WorkerHandle) -> EngineResult<()> {
        self.die(&handle.name);
        Ok(())
    }

    async fn alive(&self, handle: &WorkerHandle) -> bool {
        self.workers.lock().unwrap().get(&handle.name).is_some_and(|w| w.alive)
    }

    async fn session_id(&self, handle: &WorkerHandle) -> Option<String> {
        let workers = self.workers.lock().unwrap();
        let w = workers.get(&handle.name)?;
        Some(match &w.started_with.resume {
            Some(r) if r.fork => format!("fork-{}", handle.name),
            Some(r) => r.session.clone(),
            None => format!("session-{}", handle.name),
        })
    }

    async fn context(&self, handle: &WorkerHandle, _cwd: &Path) -> Option<ContextRead> {
        self.context_reads.fetch_add(1, Ordering::SeqCst);
        self.contexts.lock().unwrap().get(&handle.name).cloned()
    }

    async fn session_read(&self, _engine: &str, session: &str, _cwd: &Path) -> Option<SessionRead> {
        self.session_reads.lock().unwrap().get(session).cloned()
    }

    async fn live_names(&self) -> Vec<String> {
        self.workers.lock().unwrap().iter().filter(|(_, w)| w.alive).map(|(n, _)| n.clone()).collect()
    }

    async fn kill(&self, name: &str) -> EngineResult<()> {
        self.die(name);
        Ok(())
    }
}
