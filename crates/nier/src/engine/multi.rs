use super::*;
use std::sync::Arc;

pub fn worker_name(engine: &str, worker_id: i64) -> String {
    let prefix = profile_of(engine).map_or(profile::FALLBACK_PREFIX, |p| p.name_prefix);
    format!("{prefix}{worker_id}")
}

pub struct MultiEngine {
    claude: Arc<dyn Engine>,
    pi: Arc<dyn Engine>,
    codex: Arc<dyn Engine>,
    agy: Arc<dyn Engine>,
}

impl MultiEngine {
    pub fn new(claude: Arc<dyn Engine>, pi: Arc<dyn Engine>, codex: Arc<dyn Engine>, agy: Arc<dyn Engine>) -> Self {
        Self { claude, pi, codex, agy }
    }

    fn of_kind(&self, kind: EngineKind) -> &Arc<dyn Engine> {
        match kind {
            EngineKind::ClaudeCode => &self.claude,
            EngineKind::Pi => &self.pi,
            EngineKind::Codex => &self.codex,
            EngineKind::Agy => &self.agy,
        }
    }

    fn of_engine(&self, engine: &str) -> &Arc<dyn Engine> {
        self.of_kind(EngineKind::parse(engine).unwrap_or(EngineKind::DEFAULT))
    }

    fn route(&self, name: &str) -> &Arc<dyn Engine> {
        let kind = profile::profiles()
            .iter()
            .filter(|p| p.kind != EngineKind::DEFAULT && name.starts_with(p.name_prefix))
            .map(|p| p.kind)
            .next()
            .unwrap_or(EngineKind::DEFAULT);
        self.of_kind(kind)
    }
}

#[async_trait]
impl Engine for MultiEngine {
    fn capabilities(&self, engine: &str) -> &'static [&'static str] {
        self.of_engine(engine).capabilities(engine)
    }

    async fn start(&self, spec: WorkerSpec) -> EngineResult<WorkerHandle> {
        self.route(&spec.name).clone().start(spec).await
    }

    async fn attach(&self, name: &str, cwd: &Path, session_id: Option<&str>) -> EngineResult<WorkerHandle> {
        self.route(name).attach(name, cwd, session_id).await
    }

    async fn attach_from(&self, name: &str, cwd: &Path, session_id: Option<&str>, last_stored: Option<&str>) -> EngineResult<WorkerHandle> {
        self.route(name).attach_from(name, cwd, session_id, last_stored).await
    }

    async fn followed(&self, handle: &WorkerHandle, offset: u64) {
        self.route(&handle.name).followed(handle, offset).await
    }

    async fn send(&self, handle: &WorkerHandle, text: &str) -> EngineResult<()> {
        self.route(&handle.name).send(handle, text).await
    }

    async fn events(&self, handle: &WorkerHandle) -> EngineResult<mpsc::Receiver<EngineEvent>> {
        self.route(&handle.name).events(handle).await
    }

    async fn request_handoff(&self, handle: &WorkerHandle, path: &Path) -> EngineResult<()> {
        self.route(&handle.name).request_handoff(handle, path).await
    }

    async fn press(&self, handle: &WorkerHandle, key: Key) -> EngineResult<()> {
        self.route(&handle.name).press(handle, key).await
    }

    async fn input_box(&self, handle: &WorkerHandle) -> InputBox {
        self.route(&handle.name).input_box(handle).await
    }

    async fn dialog_text(&self, handle: &WorkerHandle) -> EngineResult<Option<String>> {
        self.route(&handle.name).dialog_text(handle).await
    }

    async fn stop(&self, handle: &WorkerHandle) -> EngineResult<()> {
        self.route(&handle.name).stop(handle).await
    }

    async fn alive(&self, handle: &WorkerHandle) -> bool {
        self.route(&handle.name).alive(handle).await
    }

    async fn session_id(&self, handle: &WorkerHandle) -> Option<String> {
        self.route(&handle.name).session_id(handle).await
    }

    async fn context(&self, handle: &WorkerHandle, cwd: &Path) -> Option<ContextRead> {
        self.route(&handle.name).context(handle, cwd).await
    }

    async fn session_read(&self, engine: &str, session: &str, cwd: &Path) -> Option<SessionRead> {
        self.of_engine(engine).session_read(engine, session, cwd).await
    }

    async fn live_names(&self) -> Vec<String> {
        let mut names = self.claude.live_names().await;
        for n in self.pi.live_names().await.into_iter().chain(self.codex.live_names().await).chain(self.agy.live_names().await) {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names
    }

    async fn kill(&self, name: &str) -> EngineResult<()> {
        self.route(name).kill(name).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::fake::FakeEngine;

    #[tokio::test]
    async fn names_route_to_the_right_engine() {
        let (a, b, c, d) = (Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()));
        let multi = MultiEngine::new(a.clone(), b.clone(), c.clone(), d.clone());
        let spec = |name: &str| WorkerSpec { effort: None, name: name.into(), cwd: "/tmp".into(), model: "m".into(), perm_mode: "auto".into(), env: vec![], settings_dir: "/tmp/w".into(), bootstrap: None, extra_dirs: vec![], allow_rules: vec![], resume: None, ephemeral: false };
        multi.start(spec("nier-1")).await.unwrap();
        multi.start(spec("nier-pi-2")).await.unwrap();
        multi.start(spec("nier-codex-3")).await.unwrap();
        multi.start(spec("nier-agy-4")).await.unwrap();
        assert_eq!(a.names(), vec!["nier-1".to_string()]);
        assert_eq!(b.names(), vec!["nier-pi-2".to_string()]);
        assert_eq!(c.names(), vec!["nier-codex-3".to_string()]);
        assert_eq!(d.names(), vec!["nier-agy-4".to_string()]);
        multi.send(&WorkerHandle { name: "nier-agy-4".into() }, "z").await.unwrap();
        assert_eq!(d.sent("nier-agy-4"), vec!["z".to_string()]);
        assert_eq!(multi.live_names().await.len(), 4);
        multi.send(&WorkerHandle { name: "nier-codex-3".into() }, "y").await.unwrap();
        assert_eq!(c.sent("nier-codex-3"), vec!["y".to_string()]);
        assert!(b.sent("nier-pi-2").is_empty());
        multi.send(&WorkerHandle { name: "nier-pi-2".into() }, "x").await.unwrap();
        assert_eq!(b.sent("nier-pi-2"), vec!["x".to_string()]);
        assert!(a.sent("nier-1").is_empty());
        multi.kill("nier-pi-2").await.unwrap();
        assert!(!multi.alive(&WorkerHandle { name: "nier-pi-2".into() }).await);
        assert!(multi.alive(&WorkerHandle { name: "nier-1".into() }).await);
    }

    #[test]
    fn capabilities_are_per_engine() {
        let multi = MultiEngine::new(Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()));
        assert!(multi.has("claude-code", "fork") && multi.has("claude-code", "permission_modes") && multi.has("claude-code", "session_id"));
        for engine in ["claude-code", "pi", "codex"] {
            assert!(multi.has(engine, "steer"), "{engine}");
        }
        assert!(multi.has("pi", "session_id") && multi.has("pi", "models") && multi.has("pi", "effort"));
        for cap in ["resume", "fork", "compact", "background", "tasks", "forms", "statusline", "permission_hold", "permission_modes", "warming", "tool_search"] {
            assert!(!multi.has("pi", cap), "{cap}");
        }
        assert!(multi.capabilities("unknown").is_empty());
        for cap in ["session_id", "resume", "compact", "models", "effort"] {
            assert!(multi.has("codex", cap), "{cap}");
        }
        for cap in ["fork", "background", "tasks", "forms", "statusline", "permission_hold", "permission_modes", "warming", "tool_search"] {
            assert!(!multi.has("codex", cap), "{cap}");
        }
    }

    #[test]
    fn agy_takes_no_message_during_a_turn() {
        let multi = MultiEngine::new(Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()), Arc::new(FakeEngine::new()));
        for cap in ["session_id", "resume", "compact", "models", "effort", "steps"] {
            assert!(multi.has("agy", cap), "{cap}");
        }
        for cap in ["steer", "fork", "background", "tasks", "forms", "statusline", "permission_hold", "permission_modes", "warming", "tool_search"] {
            assert!(!multi.has("agy", cap), "{cap}");
        }
    }

    #[test]
    fn worker_names_carry_the_engine_prefix() {
        assert_eq!(worker_name("claude-code", 4), "nier-4");
        assert_eq!(worker_name("pi", 4), "nier-pi-4");
        assert_eq!(worker_name("codex", 4), "nier-codex-4");
        assert_eq!(worker_name("agy", 4), "nier-agy-4");
        assert_eq!(worker_name("unknown", 4), "nier-4");
    }
}
