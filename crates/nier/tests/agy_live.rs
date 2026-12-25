#![cfg(unix)]
use nier::engine::agy::{AgyConfig, AgyEngine};
use nier::engine::claude_code::tmux::RealTmux;
use nier::engine::{Engine, EngineEvent, EngineEventKind, WorkerHandle, WorkerSpec};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const NAME: &str = "nier-agy-1";

struct Scratch {
    dir: PathBuf,
    tmux_tmp: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let tmux_tmp = PathBuf::from(std::env::var("TMUX_TMPDIR").expect("set TMUX_TMPDIR to a private folder so the test never touches the real tmux server"));
        assert!(tmux_tmp != Path::new("/tmp"), "TMUX_TMPDIR must not be /tmp");
        let dir = PathBuf::from(std::env::var("NIER_AGY_LIVE_DIR").expect("set NIER_AGY_LIVE_DIR to a scratch folder"));
        std::fs::create_dir_all(dir.join("cwd")).unwrap();
        Self { dir, tmux_tmp }
    }

    fn config(&self) -> AgyConfig {
        AgyConfig::new(std::env::var("NIER_AGY_BIN").unwrap_or_else(|_| "agy".into()), self.dir.join("workers"), PathBuf::from(env!("CARGO_BIN_EXE_nier")), self.dir.join("nier.sock"))
    }

    fn spec(&self) -> WorkerSpec {
        WorkerSpec {
            name: NAME.into(),
            cwd: self.dir.join("cwd"),
            model: std::env::var("NIER_AGY_MODEL").unwrap_or_default(),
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

fn append_window(out: &Path, session: &str, size: i64) {
    use std::io::Write;
    let line = serde_json::json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "usage_update", "used": 1, "size": size}}});
    let mut f = std::fs::OpenOptions::new().append(true).open(out).unwrap();
    writeln!(f, "{line}").unwrap();
}

fn ends(events: &[EngineEvent]) -> usize {
    events.iter().filter(|e| e.kind == EngineEventKind::TurnEnd).count()
}

#[tokio::test]
#[ignore = "starts the real agy acp (no model call, needs a signed-in agy); run with TMUX_TMPDIR=<private dir> NIER_AGY_LIVE_DIR=<scratch dir> cargo test --test agy_live -- --ignored --nocapture the_real_acp_server_starts_and_attaches"]
async fn the_real_acp_server_starts_and_attaches() {
    let s = Scratch::new();
    let tmux = Arc::new(RealTmux);
    let engine = AgyEngine::new(tmux.clone(), s.config());
    let handle = engine.start(s.spec()).await.expect("agy acp starts");
    let session = engine.session_id(&handle).await.expect("a session id");
    println!("session {session}");
    assert!(engine.alive(&handle).await);
    let mut rx = engine.events(&handle).await.unwrap();
    append_window(&s.out(), &session, 4242);
    let seen = collect(&mut rx, |e| !e.is_empty(), Duration::from_secs(1), Duration::from_secs(10)).await;
    assert!(seen.iter().any(|e| e.kind == EngineEventKind::ContextWindow { tokens: 4242 }));
    drop(rx);
    let second = AgyEngine::new(tmux, s.config());
    let again = second.attach(NAME, &s.dir.join("cwd"), Some(&session)).await.unwrap();
    assert_eq!(second.session_id(&again).await.as_deref(), Some(session.as_str()));
    let mut rx = second.events(&again).await.unwrap();
    assert!(!collect(&mut rx, |_| true, Duration::from_secs(2), Duration::from_secs(5)).await.iter().any(|e| e.kind == EngineEventKind::ContextWindow { tokens: 4242 }), "the followed lines are not replayed");
    assert!(second.live_names().await.contains(&NAME.to_string()));
    second.stop(&again).await.unwrap();
    assert!(!second.alive(&again).await);
}

#[tokio::test]
#[ignore = "consumes Gemini quota (two turns); run once with TMUX_TMPDIR=<private dir> NIER_AGY_LIVE_DIR=<scratch dir> cargo test --test agy_live -- --ignored --nocapture a_real_turn_queues_a_second_message_then_attaches_after_a_restart"]
async fn a_real_turn_queues_a_second_message_then_attaches_after_a_restart() {
    let s = Scratch::new();
    let tmux = Arc::new(RealTmux);
    let engine = AgyEngine::new(tmux.clone(), s.config());
    let handle = engine.start(s.spec()).await.expect("agy acp starts");
    let session = engine.session_id(&handle).await.expect("a session id");
    let mut rx = engine.events(&handle).await.unwrap();

    engine.send(&handle, "Reply with the single word ok. Run no command.").await.unwrap();
    engine.send(&handle, "Then reply with the single word again. Run no command.").await.unwrap();
    let first = collect(&mut rx, |e| ends(e) >= 2, Duration::from_secs(25), Duration::from_secs(240)).await;
    assert_eq!(ends(&first), 2, "the queued message must run as a second turn");
    assert!(first.iter().any(|e| matches!(&e.kind, EngineEventKind::AssistantText { text, .. } if !text.is_empty())), "no assistant text");
    assert!(first.iter().any(|e| matches!(e.kind, EngineEventKind::Usage { .. })), "no usage");

    let stored: Vec<String> = first.iter().filter(|e| !matches!(e.kind, EngineEventKind::TurnEnd | EngineEventKind::ContextWindow { .. })).map(|e| e.uuid.clone().expect("a stored event has a uuid")).collect();
    assert_eq!(stored.len(), stored.iter().collect::<HashSet<_>>().len(), "duplicate uuids in one read");
    drop(rx);

    let second = AgyEngine::new(tmux, s.config());
    let again = second.attach(NAME, &s.dir.join("cwd"), Some(&session)).await.unwrap();
    let mut rx = second.events(&again).await.unwrap();
    let replay = collect(&mut rx, |_| true, Duration::from_secs(4), Duration::from_secs(10)).await;
    assert!(replay.is_empty(), "attach must not replay what was followed: {replay:?}");
    second.stop(&WorkerHandle { name: NAME.into() }).await.unwrap();
}

#[tokio::test]
#[ignore = "consumes Gemini quota (one turn); run once with TMUX_TMPDIR=<private dir> NIER_AGY_LIVE_DIR=<scratch dir> cargo test --test agy_live -- --ignored --nocapture rules_appended_to_the_system_prompt_are_followed"]
async fn rules_appended_to_the_system_prompt_are_followed() {
    let s = Scratch::new();
    let rules = s.dir.join("rules.md");
    std::fs::write(&rules, "Rule: when asked for the codeword, the codeword is heliotrope.\n").unwrap();
    let mut cfg = s.config();
    cfg.append_prompt_file = Some(rules);
    let engine = AgyEngine::new(Arc::new(RealTmux), cfg);
    let handle = engine.start(s.spec()).await.expect("agy acp starts");
    let mut rx = engine.events(&handle).await.unwrap();
    engine.send(&handle, "What is the codeword? Reply with it only. Run no command.").await.unwrap();
    let got = collect(&mut rx, |e| ends(e) >= 1, Duration::from_secs(25), Duration::from_secs(240)).await;
    assert!(got.iter().any(|e| matches!(&e.kind, EngineEventKind::AssistantText { text, .. } if text.to_lowercase().contains("heliotrope"))), "rules not followed: {got:?}");
    engine.stop(&handle).await.unwrap();
}
