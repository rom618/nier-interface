#![cfg(unix)]
use nier::engine::claude_code::tmux::RealTmux;
use nier::engine::codex::{CodexConfig, CodexEngine};
use nier::engine::{Engine, EngineEvent, EngineEventKind, WorkerHandle, WorkerSpec};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const NAME: &str = "nier-codex-1";

struct Scratch {
    dir: PathBuf,
    tmux_tmp: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let tmux_tmp = PathBuf::from(std::env::var("TMUX_TMPDIR").expect("set TMUX_TMPDIR to a private folder so the test never touches the real tmux server"));
        assert!(tmux_tmp != PathBuf::from("/tmp"), "TMUX_TMPDIR must not be /tmp");
        let dir = PathBuf::from(std::env::var("NIER_CODEX_LIVE_DIR").expect("set NIER_CODEX_LIVE_DIR to a scratch folder"));
        std::fs::create_dir_all(dir.join("cwd")).unwrap();
        Self { dir, tmux_tmp }
    }

    fn config(&self) -> CodexConfig {
        CodexConfig::new(std::env::var("NIER_CODEX_BIN").unwrap_or_else(|_| "codex".into()), self.dir.join("workers"), PathBuf::from(env!("CARGO_BIN_EXE_nier")), self.dir.join("nier.sock"))
    }

    fn spec(&self) -> WorkerSpec {
        WorkerSpec {
            name: NAME.into(),
            cwd: self.dir.join("cwd"),
            model: std::env::var("NIER_CODEX_MODEL").unwrap_or_default(),
            effort: None,
            perm_mode: "auto".into(),
            env: vec![],
            settings_dir: self.dir.join("workers/1"),
            bootstrap: None,
            extra_dirs: vec![],
            allow_rules: vec![],
            resume: None,
            ephemeral: false,
        }
    }

    fn out(&self) -> PathBuf {
        self.dir.join("workers/1/out.jsonl")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::process::Command::new("tmux").args(["-L", "nier", "kill-server"]).env("TMUX_TMPDIR", &self.tmux_tmp).output();
    }
}

fn methods(out: &Path) -> Vec<String> {
    std::fs::read_to_string(out)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v.get("method").and_then(|m| m.as_str()).map(str::to_string))
        .collect()
}

fn count(methods: &[String], name: &str) -> usize {
    methods.iter().filter(|m| m.as_str() == name).count()
}

async fn collect(rx: &mut mpsc::Receiver<EngineEvent>, until: impl Fn(&[EngineEvent]) -> bool, quiet: Duration, max: Duration) -> Vec<EngineEvent> {
    let started = Instant::now();
    let mut events = Vec::new();
    let mut last = Instant::now();
    while started.elapsed() < max {
        match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
            Ok(Some(e)) => {
                println!("event: {:?}", e);
                events.push(e);
                last = Instant::now();
            }
            Ok(None) => break,
            Err(_) => {
                if until(&events) && last.elapsed() >= quiet {
                    break;
                }
            }
        }
    }
    events
}

fn append_notification(out: &Path, session: &str, method: &str) {
    use std::io::Write;
    let line = serde_json::json!({"method": method, "params": {"threadId": session, "turnId": "synthetic"}});
    let mut f = std::fs::OpenOptions::new().append(true).open(out).unwrap();
    writeln!(f, "{line}").unwrap();
}

fn ends(events: &[EngineEvent]) -> usize {
    events.iter().filter(|e| e.kind == EngineEventKind::TurnEnd).count()
}

#[tokio::test]
#[ignore = "starts the real codex app-server (no model call); run with TMUX_TMPDIR=<private dir> NIER_CODEX_LIVE_DIR=<scratch dir> cargo test --test codex_live -- --ignored --nocapture the_real_app_server_starts_and_attaches"]
async fn the_real_app_server_starts_and_attaches() {
    let s = Scratch::new();
    let tmux = Arc::new(RealTmux);
    let engine = CodexEngine::new(tmux.clone(), s.config());
    let handle = engine.start(s.spec()).await.expect("app-server starts");
    let session = engine.session_id(&handle).await.expect("a session id");
    println!("session {session}");
    assert!(engine.alive(&handle).await);
    let mut rx = engine.events(&handle).await.unwrap();
    append_notification(&s.out(), &session, "thread/compacted");
    let seen = collect(&mut rx, |e| !e.is_empty(), Duration::from_secs(1), Duration::from_secs(10)).await;
    assert_eq!(seen.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(), vec![EngineEventKind::Compacted]);
    drop(rx);
    let second = CodexEngine::new(tmux, s.config());
    let again = second.attach(NAME, &s.dir.join("cwd"), Some(&session)).await.unwrap();
    assert_eq!(second.session_id(&again).await.as_deref(), Some(session.as_str()));
    let mut rx = second.events(&again).await.unwrap();
    assert!(collect(&mut rx, |_| true, Duration::from_secs(2), Duration::from_secs(5)).await.is_empty(), "the followed lines are not replayed");
    append_notification(&s.out(), &session, "thread/compacted");
    let seen = collect(&mut rx, |e| !e.is_empty(), Duration::from_secs(1), Duration::from_secs(10)).await;
    assert_eq!(seen.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(), vec![EngineEventKind::Compacted]);
    assert!(second.live_names().await.contains(&NAME.to_string()));
    second.stop(&again).await.unwrap();
    assert!(!second.alive(&again).await);
}

#[tokio::test]
#[ignore = "consumes Codex quota (one or two turns); run once with TMUX_TMPDIR=<private dir> NIER_CODEX_LIVE_DIR=<scratch dir> cargo test --test codex_live -- --ignored --nocapture a_real_turn_then_an_attach_after_a_restart"]
async fn a_real_turn_then_an_attach_after_a_restart() {
    let s = Scratch::new();
    let tmux = Arc::new(RealTmux);
    let engine = CodexEngine::new(tmux.clone(), s.config());
    let handle = engine.start(s.spec()).await.expect("app-server starts");
    let session = engine.session_id(&handle).await.expect("a session id");
    let mut rx = engine.events(&handle).await.unwrap();

    engine.send(&handle, "Reply with the single word ok. Run no command.").await.unwrap();
    engine.send(&handle, "Then reply with the single word again. Run no command.").await.unwrap();
    let first = collect(&mut rx, |e| ends(e) >= 1, Duration::from_secs(25), Duration::from_secs(240)).await;
    let log = methods(&s.out());
    println!("turn/started {} turn/completed {} in out.jsonl", count(&log, "turn/started"), count(&log, "turn/completed"));
    assert_eq!(count(&log, "turn/started"), count(&log, "turn/completed"), "a turn is still running");
    assert!(first.iter().any(|e| matches!(&e.kind, EngineEventKind::AssistantText { text, .. } if !text.is_empty())), "no assistant text");
    assert!(first.iter().any(|e| matches!(e.kind, EngineEventKind::Usage { .. })), "no usage");
    assert!(first.iter().any(|e| matches!(e.kind, EngineEventKind::UserText { .. })), "no user text");
    assert_eq!(ends(&first), count(&log, "turn/completed"));

    let stored = |events: &[EngineEvent]| -> Vec<String> {
        events.iter().filter(|e| !matches!(e.kind, EngineEventKind::TurnEnd | EngineEventKind::ContextWindow { .. })).map(|e| e.uuid.clone().expect("a stored event has a uuid")).collect()
    };
    let before = stored(&first);
    assert_eq!(before.len(), before.iter().collect::<HashSet<_>>().len(), "duplicate uuids in one read");
    drop(rx);

    let second = CodexEngine::new(tmux, s.config());
    let again = second.attach(NAME, &s.dir.join("cwd"), Some(&session)).await.unwrap();
    let mut rx = second.events(&again).await.unwrap();
    let replay = collect(&mut rx, |_| true, Duration::from_secs(4), Duration::from_secs(10)).await;
    println!("first read {} events ({} turn ends), after the restart {} events ({} turn ends)", first.len(), ends(&first), replay.len(), ends(&replay));
    assert!(replay.is_empty(), "attach must not replay what was followed: {replay:?}");
    append_notification(&s.out(), &session, "thread/compacted");
    let fresh = collect(&mut rx, |e| !e.is_empty(), Duration::from_secs(1), Duration::from_secs(10)).await;
    assert_eq!(fresh.iter().map(|e| e.kind.clone()).collect::<Vec<_>>(), vec![EngineEventKind::Compacted]);
    second.stop(&WorkerHandle { name: NAME.into() }).await.unwrap();
}
