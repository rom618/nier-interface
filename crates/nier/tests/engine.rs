use nier::engine::claude_code::tmux::FakeTmux;
use nier::engine::claude_code::{AdapterConfig, ClaudeCodeEngine};
use nier::engine::{Engine, EngineEventKind, WorkerSpec};
use serde_json::json;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

fn config(dir: &std::path::Path) -> AdapterConfig {
    let mut c = AdapterConfig::new("claude".into(), dir.join("projects"), dir.join("workers"), "/opt/nier bin/nier".into(), dir.join("sock"));
    c.poll = Duration::from_millis(20);
    c.paste_delay = Duration::from_millis(0);
    c.ready_wait = Duration::from_millis(500);
    c.stop_grace = Duration::from_millis(50);
    c.handoff_wait = Duration::from_millis(300);
    c.deny_rules = vec!["Read(//secret/agent-key)".into(), "Bash(*/secret/agent-key*)".into()];
    c
}

fn spec(dir: &std::path::Path, bootstrap: Option<&str>) -> WorkerSpec {
    WorkerSpec {
        effort: None,
        name: "nier-7".into(),
        cwd: dir.join("cwd"),
        model: "haiku".into(),
        perm_mode: "auto".into(),
        env: vec![("NIER_WORKER_TOKEN".into(), "tok".into())],
        settings_dir: dir.join("w7"),
        bootstrap: bootstrap.map(String::from),
        extra_dirs: vec![dir.join("scratch")],
        allow_rules: vec![],
        resume: None,
        ephemeral: false,
    }
}

fn session_of_command(tmux: &FakeTmux) -> Option<String> {
    let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session")?;
    let command = call.args.last()?.clone();
    let mut words = command.split(' ');
    words.position(|w| w == "--session-id")?;
    words.next().map(str::to_string)
}

async fn session_soon(tmux: &FakeTmux) -> String {
    for _ in 0..200 {
        if let Some(id) = session_of_command(tmux) {
            return id;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("no new-session with --session-id: {:?}", tmux.calls());
}

fn transcript_soon(dir: &std::path::Path, spec: &WorkerSpec, tmux: &Arc<FakeTmux>) {
    let project = nier::engine::claude_code::transcript::project_dir(&dir.join("projects"), &spec.cwd);
    std::fs::create_dir_all(&project).unwrap();
    let tmux = tmux.clone();
    tokio::spawn(async move {
        let id = session_soon(&tmux).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        std::fs::write(project.join(format!("{id}.jsonl")), "{\"type\":\"mode\"}\n").unwrap();
    });
}

#[tokio::test]
async fn start_without_transcript_is_blocked_and_nothing_is_pasted() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let err = engine.start(spec(dir.path(), Some("[nier-internal] boot"))).await.unwrap_err();
    assert!(matches!(err, nier::engine::EngineError::StartBlocked));
    assert!(tmux.calls().iter().all(|c| c.args[0] != "load-buffer" && c.args[0] != "paste-buffer" && c.args[0] != "send-keys"));
    assert!(tmux.sessions().is_empty());
}

#[tokio::test]
async fn workers_carry_the_extra_env_so_la_poste_stays_out_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let mut cfg = config(dir.path());
    cfg.extra_env = nier::services::laposte::worker_env();
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg);
    let _ = engine.start(spec(dir.path(), None)).await;
    let new = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
    assert!(new.args.windows(2).any(|w| w == ["-e", "LAPOSTE_NO_MOD=1"]), "{:?}", new.args);
    assert!(new.args.windows(2).any(|w| w == ["-e", "LAPOSTE_MOD=auto"]), "{:?}", new.args);
    let plain = Arc::new(FakeTmux::default());
    let _ = ClaudeCodeEngine::new(plain.clone(), config(dir.path())).start(spec(dir.path(), None)).await;
    assert!(!plain.calls()[0].args.iter().any(|a| a.starts_with("LAPOSTE")), "off: nothing added");
}

#[cfg_attr(windows, ignore = "until step D1")]
#[tokio::test]
async fn start_builds_command_pastes_bootstrap_and_tails_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let cfg = config(dir.path());
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let boot = nier::engine::from_app("[nier-internal] boot\nline two");
    let s = spec(dir.path(), Some(&boot));
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &s.cwd);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("old.jsonl"), "{\"type\":\"user\",\"uuid\":\"old\",\"message\":{\"content\":\"old\"}}\n").unwrap();

    let project2 = project.clone();
    let tmux2 = tmux.clone();
    let writer = tokio::spawn(async move {
        let id = session_soon(&tmux2).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut f = std::fs::File::create(project2.join(format!("{id}.jsonl"))).unwrap();
        writeln!(f, "{}", json!({"type": "mode", "mode": "x"})).unwrap();
        writeln!(f, "{}", json!({"type": "user", "uuid": "u1", "message": {"content": "hi"}})).unwrap();
        writeln!(f, "{}", json!({"type": "assistant", "uuid": "a1", "message": {"id": "m1", "model": "haiku", "content": [{"type": "text", "text": "yo"}], "usage": {"output_tokens": 2}}})).unwrap();
    });

    let handle = engine.start(s).await.unwrap();
    writer.await.unwrap();
    let id = session_of_command(&tmux).unwrap();
    assert_eq!(engine.session_id(&handle).await, Some(id.clone()));
    assert!(tmux.calls()[0].args.last().unwrap().ends_with(&format!("--session-id {id}")));
    let mut rx = engine.events(&handle).await.unwrap();
    let mut kinds = Vec::new();
    for _ in 0..3 {
        kinds.push(tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind);
    }
    assert!(matches!(kinds[0], EngineEventKind::UserText { .. }));
    assert!(matches!(kinds[1], EngineEventKind::AssistantText { .. }));
    assert!(matches!(kinds[2], EngineEventKind::Usage { .. }));

    let calls: Vec<_> = tmux.calls().into_iter().filter(|c| c.args[0] != "capture-pane").collect();
    let new = &calls[0].args;
    assert_eq!(new[0], "new-session");
    assert!(new.windows(2).any(|w| w == ["-e", "NIER_WORKER_TOKEN=tok"]));
    assert!(new.windows(2).any(|w| w == ["-e", "CACHE_KEEPALIVE_DISABLE=1"]));
    let command = new.last().unwrap();
    assert!(command.starts_with("claude --settings "));
    assert!(command.contains("--model haiku --permission-mode auto --add-dir "));
    assert!(command.contains(&format!("{}scratch", std::path::MAIN_SEPARATOR)));
    let settings = std::fs::read_to_string(dir.path().join("w7/settings.json")).unwrap();
    assert!(settings.contains("Write(//") && settings.contains("/handoffs/**"), "{settings}");
    assert!(settings.contains("PermissionRequest") && settings.contains("'/opt/nier bin/nier' hook permission") && settings.contains("86400"));
    let parsed: serde_json::Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(parsed["permissions"]["deny"], json!(["Read(//secret/agent-key)", "Bash(*/secret/agent-key*)"]));
    let mcp = std::fs::read_to_string(dir.path().join("w7/mcp.json")).unwrap();
    assert!(mcp.contains("\"mcp\""));

    assert_eq!(calls[1].args[0], "load-buffer");
    assert_eq!(calls[1].stdin.as_deref(), Some(boot.as_str()));
    assert_eq!(calls[2].args[0], "paste-buffer");
    assert!(calls[2].args.contains(&"-p".to_string()));
    assert_eq!(calls[3].args, ["send-keys", "-t", "=nier-7:", "Enter"]);
}

#[tokio::test]
async fn send_only_pastes_then_enter_and_interrupt_is_escape() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    engine.send(&handle, "q").await.unwrap();
    engine.interrupt(&handle).await.unwrap();
    let keys: Vec<Vec<String>> = tmux.calls().into_iter().filter(|c| c.args[0] == "send-keys").map(|c| c.args).collect();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0][3], "Enter");
    assert_eq!(keys[1][3], "Escape");
    assert!(tmux.calls().iter().all(|c| c.args[0] != "send-keys" || c.args[3] == "Enter" || c.args[3] == "Escape"));
}

#[tokio::test]
async fn the_persons_multiline_text_is_typed_with_ctrl_j_and_nier_text_is_pasted() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    let before = tmux.calls().len();
    engine.send(&handle, &nier::engine::from_app("Question #3 was: \"Delete it?\"")).await.unwrap();
    engine.send(&handle, "- yes\n\tthe old one too").await.unwrap();
    let calls: Vec<Vec<String>> = tmux.calls()[before..].iter().map(|c| c.args.clone()).collect();
    let target = calls[1][calls[1].len() - 1].clone();
    let keys = |k: &[&str]| -> Vec<String> { ["send-keys", "-t", target.as_str()].iter().chain(k).map(|s| s.to_string()).collect() };
    assert_eq!(calls[0][0], "load-buffer", "Nier's labelled text is pasted");
    assert_eq!(calls[1][0], "paste-buffer");
    assert_eq!(calls[2], keys(&["Enter"]));
    assert_eq!(calls[3..], [keys(&["-l", "--", "- yes"]), keys(&["C-j"]), keys(&["-l", "--", "    the old one too"]), keys(&["Enter"])], "the person's lines are typed, joined by Ctrl+J, then submitted once");
}

#[tokio::test]
async fn alive_stop_and_orphan_listing() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    tmux.add_session("other-thing");
    assert!(engine.alive(&handle).await);
    assert_eq!(engine.live_names().await, vec!["nier-7".to_string()]);
    engine.stop(&handle).await.unwrap();
    assert!(!engine.alive(&handle).await);
    assert!(tmux.calls().iter().any(|c| c.args[0] == "load-buffer" && c.stdin.as_deref() == Some("/exit")));
}

#[tokio::test]
async fn handoff_waits_for_file_or_fails() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    let path = dir.path().join("handoffs/h1.md");
    let p2 = path.clone();
    let writer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        std::fs::write(p2, "state").unwrap();
    });
    engine.request_handoff(&handle, &path).await.unwrap();
    writer.await.unwrap();
    let missing = dir.path().join("handoffs/never.md");
    assert!(matches!(engine.request_handoff(&handle, &missing).await, Err(nier::engine::EngineError::HandoffMissing)));
}

#[tokio::test]
async fn session_directory_is_the_ready_signal_and_transcript_may_come_later() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let cfg = config(dir.path());
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let sp = spec(dir.path(), None);
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    std::fs::create_dir_all(project.join("memory")).unwrap();
    std::fs::write(project.join("0a1b2c3d-aaaa-bbbb-cccc-000000000009.jsonl"), "{\"type\":\"user\",\"uuid\":\"x\",\"message\":{\"content\":\"another session\"}}\n").unwrap();
    let p2 = project.clone();
    let tmux2 = tmux.clone();
    tokio::spawn(async move {
        let id = session_soon(&tmux2).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        std::fs::create_dir_all(p2.join(&id)).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::fs::write(p2.join(format!("{id}.jsonl")), "{\"type\":\"user\",\"uuid\":\"u1\",\"message\":{\"content\":\"late\"}}\n").unwrap();
    });
    let handle = engine.start(sp).await.unwrap();
    assert_eq!(engine.session_id(&handle).await, session_of_command(&tmux));
    let mut rx = engine.events(&handle).await.unwrap();
    let e = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap();
    assert!(matches!(e.kind, EngineEventKind::UserText { .. }));
}

#[tokio::test]
async fn a_cold_start_without_any_session_file_pastes_once_the_input_box_shows_then_waits_for_the_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let cfg = config(dir.path());
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let sp = spec(dir.path(), Some("[nier-internal] boot"));
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    let tmux2 = tmux.clone();
    tokio::spawn(async move {
        let id = session_soon(&tmux2).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(tmux2.calls().iter().all(|c| c.args[0] != "paste-buffer"), "nothing is pasted before the input box shows");
        tmux2.set_pane("Claude Code\n────────\n❯ \n────────\n");
        for _ in 0..200 {
            if tmux2.calls().iter().any(|c| c.args[0] == "send-keys") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join(format!("{id}.jsonl")), "{\"type\":\"user\",\"uuid\":\"u1\",\"message\":{\"content\":\"[nier-internal] boot\"}}\n").unwrap();
    });
    let handle = engine.start(sp).await.unwrap();
    assert_eq!(engine.session_id(&handle).await, session_of_command(&tmux));
    let calls = tmux.calls();
    let paste = calls.iter().position(|c| c.args[0] == "paste-buffer").unwrap();
    assert!(calls[..paste].iter().any(|c| c.args[0] == "capture-pane"));
}

#[tokio::test]
async fn a_bootstrap_that_never_reaches_the_transcript_blocks_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    tmux.set_pane("────────\n❯ \n────────\n");
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let err = engine.start(spec(dir.path(), Some("[nier-internal] boot"))).await.unwrap_err();
    assert!(matches!(err, nier::engine::EngineError::StartBlocked));
    assert!(tmux.calls().iter().any(|c| c.args[0] == "paste-buffer"));
    assert!(tmux.sessions().is_empty());
}

#[tokio::test]
async fn a_resume_waits_for_the_input_box_before_anything_is_pasted() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let mut cfg = config(dir.path());
    cfg.resume_settle = Duration::from_millis(10);
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let mut sp = spec(dir.path(), None);
    sp.resume = Some(nier::engine::Resume { session: "s-old".into(), fork: false });
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("s-old.jsonl"), "{\"type\":\"user\",\"uuid\":\"u0\",\"message\":{\"content\":\"before\"}}\n").unwrap();
    let err = engine.start(sp.clone()).await.unwrap_err();
    assert!(matches!(err, nier::engine::EngineError::StartBlocked), "no input box, no resumed worker");
    assert!(tmux.sessions().is_empty());
    tmux.set_pane("────────\n❯ \n────────\n");
    let handle = engine.start(sp).await.unwrap();
    assert_eq!(engine.session_id(&handle).await.as_deref(), Some("s-old"));
    let new = tmux.calls().into_iter().rev().find(|c| c.args[0] == "new-session").unwrap();
    assert!(new.args.last().unwrap().contains("--resume s-old"));
}

#[tokio::test]
async fn a_throwaway_without_a_session_to_fork_starts_a_new_one_and_discards_it() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let mut cfg = config(dir.path());
    cfg.resume_settle = Duration::from_millis(10);
    let engine = ClaudeCodeEngine::new(tmux.clone(), cfg.clone());
    let mut sp = spec(dir.path(), Some("route this"));
    sp.ephemeral = true;
    let err = engine.start(sp.clone()).await.unwrap_err();
    assert!(matches!(err, nier::engine::EngineError::NotReady(_)), "no input box, no question pasted: {err}");
    assert!(!tmux.calls().iter().any(|c| c.args[0] == "paste-buffer") && tmux.sessions().is_empty());
    tmux.set_pane("────────\n❯ \n────────\n");
    let handle = engine.start(sp.clone()).await.unwrap();
    let session = engine.session_id(&handle).await.unwrap();
    let new = tmux.calls().into_iter().rev().find(|c| c.args[0] == "new-session").unwrap();
    let command = new.args.last().unwrap();
    assert!(command.contains(&format!("--session-id {session}")) && command.contains("--tools ''") && !command.contains("--resume"), "{command}");
    assert!(!command.contains("route this") && tmux.calls().iter().any(|c| c.args[0] == "paste-buffer"), "the question is pasted once the input box shows");
    let project = nier::engine::claude_code::transcript::project_dir(&cfg.projects_dir, &sp.cwd);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(format!("{session}.jsonl")), "{}\n").unwrap();
    engine.stop(&handle).await.unwrap();
    assert!(!project.join(format!("{session}.jsonl")).exists(), "a throwaway session leaves no transcript");
    sp.resume = Some(nier::engine::Resume { session: "s-old".into(), fork: false });
    assert!(engine.start(sp).await.is_err(), "a throwaway never resumes a session in place");
}

mod pi {
    use super::*;
    use nier::engine::pi::{PiConfig, PiEngine};

    fn pcfg(dir: &std::path::Path) -> PiConfig {
        let mut c = PiConfig::new("pi".into(), dir.join("pi-sessions"), "/opt/nier/bin/nier".into(), dir.join("sock"));
        c.poll = Duration::from_millis(20);
        c.paste_delay = Duration::from_millis(0);
        c.ready_wait = Duration::from_millis(300);
        c.settle = Duration::from_millis(10);
        c.stop_grace = Duration::from_millis(50);
        c.handoff_wait = Duration::from_millis(300);
        c.retry_wait = Duration::from_millis(100);
        c
    }

    #[tokio::test]
    async fn a_final_pi_error_ends_the_turn_once_the_session_file_is_quiet() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let cfg = pcfg(dir.path());
        let engine = PiEngine::new(tmux.clone(), cfg.clone());
        let sp = spec(dir.path(), None);
        std::fs::create_dir_all(&sp.cwd).unwrap();
        let sdir = nier::engine::pi::transcript::session_dir(&cfg.sessions_root, &sp.cwd);
        let s2 = sdir.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            std::fs::create_dir_all(&s2).unwrap();
        });
        let handle = engine.start(sp).await.unwrap();
        let id = engine.session_id(&handle).await.unwrap();
        let file = sdir.join(format!("2026-11-30T22-00-00-000Z_{id}.jsonl"));
        let error = json!({"type": "message", "id": "a1", "message": {"role": "assistant", "stopReason": "error", "content": [{"type": "text", "text": "overloaded"}]}});
        std::fs::write(&file, format!("{}\n", error)).unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let first = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind;
        assert!(matches!(first, EngineEventKind::AssistantText { .. }));
        let began = std::time::Instant::now();
        let end = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind;
        assert_eq!(end, EngineEventKind::TurnEnd);
        assert!(began.elapsed() >= Duration::from_millis(50), "{:?}", began.elapsed());
        engine.stop(&handle).await.unwrap();
    }

    #[tokio::test]
    async fn pi_workers_carry_the_extra_env_too() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let mut cfg = pcfg(dir.path());
        cfg.extra_env = nier::services::laposte::worker_env();
        let sp = spec(dir.path(), None);
        std::fs::create_dir_all(&sp.cwd).unwrap();
        let _ = PiEngine::new(tmux.clone(), cfg).start(sp).await;
        let new = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
        assert!(new.args.windows(2).any(|w| w == ["-e", "LAPOSTE_NO_MOD=1"]) && new.args.windows(2).any(|w| w == ["-e", "LAPOSTE_MOD=auto"]), "{:?}", new.args);
    }

    #[tokio::test]
    async fn starts_pi_in_tmux_writes_mcp_config_and_tails_the_session_file() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let cfg = pcfg(dir.path());
        let engine = PiEngine::new(tmux.clone(), cfg.clone());
        let sp = spec(dir.path(), Some("[nier-internal] boot"));
        std::fs::create_dir_all(&sp.cwd).unwrap();
        let sdir = nier::engine::pi::transcript::session_dir(&cfg.sessions_root, &sp.cwd);
        let s2 = sdir.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            std::fs::create_dir_all(&s2).unwrap();
        });
        let handle = engine.start(sp.clone()).await.unwrap();
        let id = engine.session_id(&handle).await.unwrap();
        let calls = tmux.calls();
        let cmd = calls[0].args.last().unwrap();
        assert!(cmd.starts_with(&format!("pi --session-id {id} --approve")), "{cmd}");
        assert!(calls[0].args.windows(2).any(|w| w == ["-e", "NIER_WORKER_TOKEN=tok"]));
        assert_eq!(calls[1].stdin.as_deref(), Some("[nier-internal] boot"));
        let mcp = std::fs::read_to_string(sp.cwd.join(".pi/mcp.json")).unwrap();
        assert!(mcp.contains("\"nier\"") && mcp.contains("NIER_WORKER_TOKEN"));

        let file = sdir.join(format!("2026-11-30T22-00-00-000Z_{id}.jsonl"));
        let lines = [
            json!({"type": "session", "version": 3, "id": id}),
            json!({"type": "message", "id": "u1", "timestamp": "2026-11-30T22:00:01.000Z", "message": {"role": "user", "content": [{"type": "text", "text": "hi"}]}}),
            json!({"type": "message", "id": "a1", "timestamp": "2026-11-30T22:00:02.000Z", "message": {"role": "assistant", "model": "qwen", "stopReason": "stop", "content": [{"type": "text", "text": "yo"}], "usage": {"input": 1, "output": 2, "cacheRead": 3, "cacheWrite": 4}}}),
        ];
        std::fs::write(&file, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let mut kinds = Vec::new();
        for _ in 0..3 {
            kinds.push(tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.unwrap().unwrap().kind);
        }
        assert!(matches!(kinds[0], EngineEventKind::UserText { .. }));
        assert!(matches!(kinds[1], EngineEventKind::AssistantText { .. }));
        assert!(matches!(kinds[2], EngineEventKind::Usage { .. }));
        engine.interrupt(&handle).await.unwrap();
        assert!(tmux.calls().iter().any(|c| c.args == ["send-keys", "-t", "=nier-7:", "Escape"]));
        engine.stop(&handle).await.unwrap();
        assert!(tmux.calls().iter().any(|c| c.stdin.as_deref() == Some("/quit")));
        assert!(!engine.alive(&handle).await);
    }

    #[tokio::test]
    async fn a_pi_mcp_file_that_is_not_json_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let engine = PiEngine::new(tmux.clone(), pcfg(dir.path()));
        let sp = spec(dir.path(), None);
        std::fs::create_dir_all(sp.cwd.join(".pi")).unwrap();
        std::fs::write(sp.cwd.join(".pi/mcp.json"), "// hand written\n{servers: 1}").unwrap();
        let err = engine.start(sp.clone()).await.unwrap_err();
        assert!(err.to_string().contains("mcp.json is not a JSON object") && err.to_string().contains("does not overwrite"), "{err}");
        assert_eq!(std::fs::read_to_string(sp.cwd.join(".pi/mcp.json")).unwrap(), "// hand written\n{servers: 1}");
        assert!(tmux.calls().is_empty());
    }

    #[tokio::test]
    async fn start_without_a_session_directory_is_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let engine = PiEngine::new(tmux.clone(), pcfg(dir.path()));
        let sp = spec(dir.path(), Some("[nier-internal] boot"));
        std::fs::create_dir_all(&sp.cwd).unwrap();
        let err = engine.start(sp).await.unwrap_err();
        assert!(matches!(err, nier::engine::EngineError::StartBlocked));
        assert!(tmux.calls().iter().all(|c| c.args[0] != "paste-buffer"));
        assert!(tmux.sessions().is_empty());
    }
}

#[tokio::test]
async fn ctrl_b_is_sent_as_tmux_c_b() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    engine.press(&handle, nier::engine::Key::CtrlB).await.unwrap();
    let keys: Vec<Vec<String>> = tmux.calls().into_iter().filter(|c| c.args[0] == "send-keys").map(|c| c.args).collect();
    assert_eq!(keys.len(), nier::engine::claude_code::adapter::CTRL_B_PRESSES);
    assert!(keys.iter().all(|k| k[3] == "C-b"));
}

#[tokio::test]
async fn enter_is_one_bare_tmux_enter_and_the_box_is_read_from_the_pane() {
    use nier::engine::InputBox;
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let engine = ClaudeCodeEngine::new(tmux.clone(), config(dir.path()));
    let sp = spec(dir.path(), None);
    transcript_soon(dir.path(), &sp, &tmux);
    let handle = engine.start(sp).await.unwrap();
    engine.press(&handle, nier::engine::Key::Enter).await.unwrap();
    let keys: Vec<Vec<String>> = tmux.calls().into_iter().filter(|c| c.args[0] == "send-keys").map(|c| c.args).collect();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0][3], "Enter");
    tmux.set_pane("────────\n❯ typed but not sent\n────────\n");
    assert_eq!(engine.input_box(&handle).await, InputBox::Text("typed but not sent".into()));
    tmux.set_pane("────────\n❯ \n────────\n");
    assert_eq!(engine.input_box(&handle).await, InputBox::Text(String::new()));
    tmux.set_pane("Do you want to proceed?\n❯ 1. Yes\n  2. No\n");
    assert_eq!(engine.input_box(&handle).await, InputBox::Hidden);
}

#[cfg(unix)]
mod codex {
    use nier::engine::claude_code::tmux::FakeTmux;
    use nier::engine::codex::{CodexConfig, CodexEngine};
    use nier::engine::{Engine, EngineError, EngineEvent, EngineEventKind, Key, Resume, WorkerSpec};
    use serde_json::{Value, json};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::AsyncBufReadExt;
    use tokio::net::unix::pipe;

    type Lines = Arc<Mutex<Vec<Value>>>;

    fn config(dir: &Path) -> CodexConfig {
        let mut c = CodexConfig::new("codex".into(), dir.to_path_buf(), "/opt/nier bin/nier".into(), dir.join("sock"));
        c.poll = Duration::from_millis(20);
        c.ready_wait = Duration::from_millis(600);
        c.handoff_wait = Duration::from_millis(300);
        c.extra_env = vec![("NIER_LAPOSTE".into(), "x".into())];
        c
    }

    fn spec(dir: &Path, resume: Option<&str>) -> WorkerSpec {
        WorkerSpec {
            effort: Some("high".into()),
            name: "nier-codex-7".into(),
            cwd: dir.join("cwd"),
            model: "astra".into(),
            perm_mode: "auto".into(),
            env: vec![("NIER_WORKER_TOKEN".into(), "tok".into())],
            settings_dir: dir.join("7"),
            bootstrap: None,
            extra_dirs: vec![],
            allow_rules: vec![],
            resume: resume.map(|s| Resume { session: s.into(), fork: false }),
            ephemeral: false,
        }
    }

    fn mkfifo(path: &Path) {
        assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
    }

    fn append(path: &Path, v: &Value) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        writeln!(f, "{v}").unwrap();
    }

    fn read_input(fifo: PathBuf, out: PathBuf, answer: Option<Value>, lines: Lines) {
        let receiver = pipe::OpenOptions::new().read_write(true).open_receiver(&fifo).unwrap();
        tokio::spawn(async move {
            let mut reader = tokio::io::BufReader::new(receiver).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                let is_start = v["id"] == 2;
                lines.lock().unwrap().push(v);
                if is_start && let Some(a) = &answer {
                    append(&out, a);
                }
            }
        });
    }

    fn fake_server(dir: &Path, tmux: &Arc<FakeTmux>, answer: Option<Value>) -> Lines {
        let lines: Lines = Arc::default();
        let (tmux, l, fifo, out) = (tmux.clone(), lines.clone(), dir.join("7/in"), dir.join("7/out.jsonl"));
        tokio::spawn(async move {
            while !tmux.calls().iter().any(|c| c.args[0] == "new-session") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            mkfifo(&fifo);
            read_input(fifo, out, answer, l);
        });
        lines
    }

    fn started(session: &str) -> Value {
        json!({"id": 2, "result": {"thread": {"id": session, "status": {"type": "idle"}}, "model": "gpt-6-astra", "modelProvider": "ccflare", "reasoningEffort": "high"}})
    }

    async fn wait_lines(lines: &Lines, n: usize) -> Vec<Value> {
        for _ in 0..300 {
            if lines.lock().unwrap().len() >= n {
                return lines.lock().unwrap().clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {n} lines, got {:?}", lines.lock().unwrap());
    }

    async fn next_raw(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> EngineEvent {
        tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.expect("event in time").expect("channel open")
    }

    async fn next(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> EngineEvent {
        loop {
            let e = next_raw(rx).await;
            if !matches!(e.kind, EngineEventKind::Followed { .. }) {
                return e;
            }
        }
    }

    fn turn_started(turn: &str) -> Value {
        json!({"method": "turn/started", "params": {"threadId": "t1", "turn": {"id": turn, "items": [], "status": "inProgress"}}})
    }

    fn user_item(turn: &str, text: &str) -> Value {
        json!({"method": "item/completed", "params": {"threadId": "t1", "turnId": turn, "completedAtMs": 1, "item": {"type": "userMessage", "id": "u1", "content": [{"type": "text", "text": text, "text_elements": []}]}}})
    }

    #[tokio::test]
    async fn a_cold_start_writes_initialize_then_thread_start_and_reads_the_session_id() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("t1"));
        let l = wait_lines(&lines, 3).await;
        assert_eq!((l[0]["id"].clone(), l[0]["method"].as_str()), (json!(1), Some("initialize")));
        assert_eq!(l[0]["params"]["clientInfo"]["name"], "nier");
        let opt_out = l[0]["params"]["capabilities"]["optOutNotificationMethods"].as_array().unwrap();
        assert!(opt_out.iter().any(|m| m == "item/agentMessage/delta") && opt_out.iter().any(|m| m == "remoteControl/status/changed"));
        assert_eq!(l[1], json!({"method": "initialized"}));
        assert_eq!(l[2]["method"], "thread/start");
        assert_eq!(l[2]["params"]["approvalPolicy"], "never");
        assert_eq!(l[2]["params"]["sandbox"], "danger-full-access");
        assert_eq!(l[2]["params"]["model"], "astra");
        assert_eq!(l[2]["params"]["ephemeral"], false);
        assert_eq!(l[2]["params"]["cwd"], dir.path().join("cwd").to_string_lossy().as_ref());
        let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
        assert_eq!(call.args[3], "nier-codex-7");
        assert!(call.args.windows(2).any(|w| w == ["-e", "NIER_WORKER_TOKEN=tok"]));
        assert!(call.args.windows(2).any(|w| w[0] == "-e" && w[1].starts_with("NIER_SOCKET=")));
        assert!(call.args.windows(2).any(|w| w == ["-e", "NIER_LAPOSTE=x"]));
        let script = call.args.last().unwrap();
        assert!(script.contains("app-server --listen stdio://") && script.contains("exec 3<>"), "{script}");
        assert!(engine.alive(&handle).await);
        assert_eq!(engine.live_names().await, vec!["nier-codex-7".to_string()]);
    }

    #[tokio::test]
    async fn a_resume_writes_thread_resume_with_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("old-session")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), Some("old-session"))).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("old-session"));
        let l = wait_lines(&lines, 3).await;
        assert_eq!(l[2]["method"], "thread/resume");
        assert_eq!(l[2]["params"]["threadId"], "old-session");
        assert_eq!(l[2]["params"]["approvalPolicy"], "never");
        assert!(l[2]["params"].get("ephemeral").is_none());
    }

    #[tokio::test]
    async fn send_starts_a_turn_steers_a_running_one_compacts_and_interrupts() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let out = dir.path().join("7/out.jsonl");

        engine.send(&handle, "hello").await.unwrap();
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3]["method"], "turn/start");
        assert!(l[3]["id"].as_i64().unwrap() > 1_000_000_000_000);
        assert_eq!(l[3]["params"], json!({"threadId": "t1", "input": [{"type": "text", "text": "hello"}], "model": "astra", "effort": "high"}));

        append(&out, &turn_started("turn-a"));
        append(&out, &user_item("turn-a", "hello"));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::UserText { .. }));

        engine.send(&handle, "and also this").await.unwrap();
        let l = wait_lines(&lines, 5).await;
        assert_eq!(l[4]["method"], "turn/steer");
        assert_eq!(l[4]["params"], json!({"threadId": "t1", "expectedTurnId": "turn-a", "input": [{"type": "text", "text": "and also this"}]}));

        engine.send(&handle, "/compact the middle").await.unwrap();
        let l = wait_lines(&lines, 6).await;
        assert_eq!((l[5]["method"].as_str(), &l[5]["params"]), (Some("thread/compact/start"), &json!({"threadId": "t1"})));

        engine.press(&handle, Key::Escape).await.unwrap();
        let l = wait_lines(&lines, 7).await;
        assert_eq!((l[6]["method"].as_str(), &l[6]["params"]), (Some("turn/interrupt"), &json!({"threadId": "t1", "turnId": "turn-a"})));

        engine.send(&handle, "/quit").await.unwrap();
        append(&out, &json!({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "turn-a", "items": [], "status": "interrupted"}}}));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::UserText { ref text } if text == "[Request interrupted by user]"));
        engine.press(&handle, Key::Escape).await.unwrap();
        engine.send(&handle, "next").await.unwrap();
        let l = wait_lines(&lines, 8).await;
        assert_eq!(l.len(), 8);
        assert_eq!(l[7]["method"], "turn/start");
        assert!(matches!(engine.press(&handle, Key::CtrlB).await, Err(EngineError::Failed(m)) if m.contains("no background")));
    }

    #[tokio::test]
    async fn the_bootstrap_is_the_first_turn() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.bootstrap = Some("[nier-internal] boot".into());
        engine.start(sp).await.unwrap();
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3]["method"], "turn/start");
        assert_eq!(l[3]["params"]["input"][0]["text"], "[nier-internal] boot");
    }

    #[tokio::test]
    async fn a_server_request_is_declined_with_method_not_found_and_shown() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        append(&dir.path().join("7/out.jsonl"), &json!({"id": 0, "method": "item/commandExecution/requestApproval", "params": {"threadId": "t1", "turnId": "x", "itemId": "c"}}));
        let e = next(&mut rx).await;
        assert!(matches!(e.kind, EngineEventKind::Notice { ref text } if text.contains("item/commandExecution/requestApproval") && text.contains("declined")));
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3]["id"], 0);
        assert_eq!(l[3]["error"]["code"], -32601);
        assert!(l[3]["error"]["message"].as_str().unwrap().contains("item/commandExecution/requestApproval"));
    }

    #[tokio::test]
    async fn no_answer_blocks_the_start_and_kills_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, None);
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(err, EngineError::StartBlocked), "{err}");
        assert!(tmux.sessions().is_empty());
        assert!(tmux.calls().iter().any(|c| c.args[0] == "kill-session"));
        assert_eq!(lines.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn no_answer_with_something_in_err_log_says_what() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, None);
        let (t2, err_log) = (tmux.clone(), dir.path().join("7/err.log"));
        tokio::spawn(async move {
            while !t2.calls().iter().any(|c| c.args[0] == "new-session") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            std::fs::write(err_log, "Error: unknown configuration key\n").unwrap();
        });
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("unknown configuration key")), "{err}");
        assert!(tmux.sessions().is_empty());
    }

    #[tokio::test]
    async fn an_error_answer_fails_the_start_and_kills_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(json!({"id": 2, "error": {"code": -32600, "message": "no such model"}})));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("thread/start") && m.contains("no such model")), "{err}");
        assert!(tmux.sessions().is_empty());
    }

    #[tokio::test]
    async fn attach_after_a_restart_rereads_the_file_and_knows_the_open_turn() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-codex-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        append(&out, &started("t1"));
        append(&out, &turn_started("turn-a"));
        append(&out, &user_item("turn-a", "hello"));
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());

        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-codex-7", &dir.path().join("cwd"), Some("t1")).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("t1"));
        assert!(engine.alive(&handle).await);
        let mut rx = engine.events(&handle).await.unwrap();
        let e = next(&mut rx).await;
        assert_eq!(e.uuid.as_deref(), Some("codex:t1:turn-a:u1:user"));
        engine.send(&handle, "more").await.unwrap();
        let l = wait_lines(&lines, 1).await;
        assert_eq!(l[0]["method"], "turn/steer");
        assert_eq!(l[0]["params"]["expectedTurnId"], "turn-a");
        assert!(tmux.calls().iter().all(|c| c.args[0] != "new-session"));
        assert!(matches!(engine.attach("nier-7", Path::new("/"), Some("t1")).await, Err(EngineError::Failed(_))));
        assert!(matches!(engine.attach("nier-codex-7", Path::new("/"), None).await, Err(EngineError::Failed(_))));
    }

    #[tokio::test]
    async fn attach_after_a_restart_skips_what_was_followed_but_keeps_the_open_turn_and_new_lines() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-codex-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());
        append(&out, &started("t1"));
        append(&out, &turn_started("turn-a"));
        append(&out, &user_item("turn-a", "hello"));
        append(&out, &json!({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "turn-a", "items": [], "status": "completed"}}}));

        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-codex-7", &dir.path().join("cwd"), Some("t1")).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::UserText { .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd));
        let EngineEventKind::Followed { offset } = next_raw(&mut rx).await.kind else { panic!("no read position after the events") };
        assert_eq!(offset, std::fs::metadata(&out).unwrap().len());
        assert!(!dir.path().join("7/followed").exists(), "the position is saved only when the pump says the events are stored");
        engine.followed(&handle, offset).await;
        assert_eq!(std::fs::read_to_string(dir.path().join("7/followed")).unwrap(), offset.to_string());
        engine.stop(&handle).await.unwrap();
        drop(rx);

        append(&out, &turn_started("turn-b"));
        append(&out, &json!({"method": "thread/compacted", "params": {"threadId": "t1", "turnId": "turn-b"}}));
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-codex-7");
        let engine = CodexEngine::new(tmux, config(dir.path()));
        let handle = engine.attach("nier-codex-7", &dir.path().join("cwd"), Some("t1")).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let e = next(&mut rx).await;
        assert_eq!(e.kind, EngineEventKind::Compacted);
        assert!(matches!(next_raw(&mut rx).await.kind, EngineEventKind::Followed { .. }));
        assert!(tokio::time::timeout(Duration::from_millis(600), rx.recv()).await.is_err(), "nothing else is replayed");
        engine.send(&handle, "more").await.unwrap();
        let l = wait_lines(&lines, 1).await;
        assert_eq!((l[0]["method"].as_str(), l[0]["params"]["expectedTurnId"].as_str()), (Some("turn/steer"), Some("turn-b")));
    }

    #[tokio::test]
    async fn stop_kills_the_session_and_forgets_the_worker() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        engine.stop(&handle).await.unwrap();
        assert!(!engine.alive(&handle).await);
        assert!(matches!(engine.send(&handle, "x").await, Err(EngineError::NoWorker(_))));
        assert!(engine.session_id(&handle).await.is_none());
    }

    #[tokio::test]
    async fn handoff_waits_for_the_file_or_fails() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started("t1")));
        let engine = CodexEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        let path = dir.path().join("handoff/h.md");
        assert!(matches!(engine.request_handoff(&handle, &path).await, Err(EngineError::HandoffMissing)));
        let l = wait_lines(&lines, 4).await;
        assert!(l[3]["params"]["input"][0]["text"].as_str().unwrap().contains(&*path.to_string_lossy()));
        let p2 = path.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            std::fs::write(p2, "summary").unwrap();
        });
        engine.request_handoff(&handle, &path).await.unwrap();
    }
}

#[cfg(unix)]
mod agy {
    use nier::engine::agy::{AgyConfig, AgyEngine};
    use nier::engine::claude_code::tmux::FakeTmux;
    use nier::engine::{Engine, EngineError, EngineEvent, EngineEventKind, Key, Resume, WorkerSpec};
    use serde_json::{Value, json};
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::AsyncBufReadExt;
    use tokio::net::unix::pipe;

    type Lines = Arc<Mutex<Vec<Value>>>;

    const SESSION: &str = "sess-1";

    fn config(dir: &Path) -> AgyConfig {
        let mut c = AgyConfig::new("agy".into(), dir.to_path_buf(), "/nier bin/nier".into(), dir.join("sock"));
        c.poll = Duration::from_millis(20);
        c.ready_wait = Duration::from_millis(600);
        c.handoff_wait = Duration::from_millis(300);
        c.extra_env = vec![("NIER_LAPOSTE".into(), "x".into())];
        c
    }

    fn spec(dir: &Path, resume: Option<&str>) -> WorkerSpec {
        WorkerSpec {
            effort: Some("high".into()),
            name: "nier-agy-7".into(),
            cwd: dir.join("cwd"),
            model: "gemini-4-hydrogen".into(),
            perm_mode: "auto".into(),
            env: vec![("NIER_WORKER_TOKEN".into(), "tok".into()), ("NIER_AGENT_KEY".into(), "agent".into())],
            settings_dir: dir.join("7"),
            bootstrap: None,
            extra_dirs: vec![],
            allow_rules: vec![],
            resume: resume.map(|s| Resume { session: s.into(), fork: false }),
            ephemeral: false,
        }
    }

    fn mkfifo(path: &Path) {
        assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
    }

    fn append(path: &Path, v: &Value) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        writeln!(f, "{v}").unwrap();
    }

    fn read_input(fifo: PathBuf, out: PathBuf, start: Option<Value>, lines: Lines) {
        let receiver = pipe::OpenOptions::new().read_write(true).open_receiver(&fifo).unwrap();
        tokio::spawn(async move {
            let mut reader = tokio::io::BufReader::new(receiver).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                let id = v["id"].clone();
                lines.lock().unwrap().push(v);
                if id == 1 {
                    append(&out, &json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1}}));
                }
                if id == 2
                    && let Some(a) = &start
                {
                    append(&out, a);
                }
            }
        });
    }

    fn fake_server(dir: &Path, tmux: &Arc<FakeTmux>, start: Option<Value>) -> Lines {
        let lines: Lines = Arc::default();
        let (tmux, l, fifo, out) = (tmux.clone(), lines.clone(), dir.join("7/in"), dir.join("7/out.jsonl"));
        tokio::spawn(async move {
            while !tmux.calls().iter().any(|c| c.args[0] == "new-session") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            mkfifo(&fifo);
            read_input(fifo, out, start, l);
        });
        lines
    }

    fn started() -> Value {
        json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": SESSION, "models": {"currentModelId": "gemini-4-hydrogen-high"}}})
    }

    async fn wait_lines(lines: &Lines, n: usize) -> Vec<Value> {
        for _ in 0..300 {
            if lines.lock().unwrap().len() >= n {
                return lines.lock().unwrap().clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {n} lines, got {:?}", lines.lock().unwrap());
    }

    async fn next_raw(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> EngineEvent {
        tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.expect("event in time").expect("channel open")
    }

    async fn next(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> EngineEvent {
        loop {
            let e = next_raw(rx).await;
            if !matches!(e.kind, EngineEventKind::Followed { .. }) {
                return e;
            }
        }
    }

    fn chunk(message: &str, text: &str) -> Value {
        json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": SESSION, "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}, "messageId": message}}})
    }

    fn end_turn(id: i64) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn", "usage": {"inputTokens": 10, "outputTokens": 2, "cachedReadTokens": 5, "cachedWriteTokens": 0, "totalTokens": 17}}})
    }

    #[tokio::test]
    async fn a_cold_start_initializes_creates_the_session_with_the_mcp_server_and_the_rules_and_sets_the_effort() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("cwd")).unwrap();
        let rules = dir.path().join("rules.md");
        std::fs::write(&rules, "worker rule\n").unwrap();
        let key = dir.path().join("aether-key");
        std::fs::write(&key, "k-1\n").unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let mut cfg = config(dir.path());
        cfg.context_command = Some("echo context-line".into());
        cfg.append_prompt_file = Some(rules);
        cfg.aether = Some(("https://a.test".into(), key));
        let engine = AgyEngine::new(tmux.clone(), cfg);
        let handle = engine.start(spec(dir.path(), None)).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some(SESSION));
        let l = wait_lines(&lines, 4).await;
        assert_eq!((l[0]["id"].clone(), l[0]["method"].as_str()), (json!(1), Some("initialize")));
        assert_eq!(l[0]["params"], json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false}}));
        assert_eq!(l[1]["method"], "session/new");
        assert_eq!(l[1]["jsonrpc"], "2.0");
        assert_eq!(l[1]["params"]["cwd"], dir.path().join("cwd").to_string_lossy().as_ref());
        assert_eq!(l[1]["params"]["mcpServers"], json!([{"name": "nier", "command": "/nier bin/nier", "args": ["mcp"], "env": [
            {"name": "NIER_WORKER_TOKEN", "value": "tok"}, {"name": "NIER_AGENT_KEY", "value": "agent"}, {"name": "NIER_SOCKET", "value": dir.path().join("sock").to_string_lossy()}]}]));
        assert_eq!(l[1]["params"]["_meta"]["antigravity"]["systemPrompt"]["append"], "context-line\n\nworker rule");
        assert_eq!(l[2]["method"], "session/set_config_option");
        assert_eq!(l[2]["params"], json!({"sessionId": SESSION, "configId": "model", "value": "gemini-4-hydrogen"}));
        assert_eq!(l[3]["method"], "session/set_config_option");
        assert_eq!(l[3]["params"], json!({"sessionId": SESSION, "configId": "thought_level", "value": "high"}));
        let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
        assert_eq!(call.args[3], "nier-agy-7");
        assert!(call.args.windows(2).any(|w| w == ["-e", "NIER_WORKER_TOKEN=tok"]));
        assert!(call.args.windows(2).any(|w| w == ["-e", "NIER_LAPOSTE=x"]));
        assert!(call.args.windows(2).any(|w| w == ["-e", "CLOUD_CODE_URL=https://a.test/v1/gemini/k/k-1"]));
        let script = call.args.last().unwrap();
        assert!(script.contains("acp --dangerously-skip-permissions --disable-telemetry") && script.contains("exec 3<>") && !script.contains("tok") && !script.contains("k-1"), "{script}");
        assert!(engine.alive(&handle).await);
        assert_eq!(engine.live_names().await, vec!["nier-agy-7".to_string()]);
    }

    #[tokio::test]
    async fn without_rules_aether_or_effort_the_start_sends_only_what_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        sp.bootstrap = Some("[nier-internal] boot".into());
        engine.start(sp).await.unwrap();
        let l = wait_lines(&lines, 4).await;
        assert!(l[1]["params"].get("_meta").is_none());
        assert_eq!(l[3]["method"], "session/prompt");
        assert_eq!(l[3]["params"], json!({"sessionId": SESSION, "prompt": [{"type": "text", "text": "[nier-internal] boot"}]}));
        let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
        assert!(!call.args.iter().any(|a| a.starts_with("CLOUD_CODE_URL")));
    }

    #[tokio::test]
    async fn a_resume_writes_session_resume_without_the_rules() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "old-session"}})));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), Some("old-session"));
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some("old-session"));
        let l = wait_lines(&lines, 2).await;
        assert_eq!(l[1]["method"], "session/resume");
        assert_eq!(l[1]["params"]["sessionId"], "old-session");
        assert!(l[1]["params"].get("_meta").is_none());
        assert!(l[1]["params"]["mcpServers"][0]["name"] == "nier");
    }

    #[tokio::test]
    async fn send_prompts_queues_during_a_turn_sends_the_queue_after_it_compacts_cancels_and_ignores_quit() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let out = dir.path().join("7/out.jsonl");

        engine.send(&handle, "hello").await.unwrap();
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3]["method"], "session/prompt");
        let base = l[3]["id"].as_i64().unwrap();
        assert!(base > 1_000_000_000_000);
        assert_eq!(l[3]["params"], json!({"sessionId": SESSION, "prompt": [{"type": "text", "text": "hello"}]}));

        engine.send(&handle, "and this").await.unwrap();
        engine.send(&handle, "and that").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(lines.lock().unwrap().len(), 4, "nothing is sent while the turn runs");

        append(&out, &chunk("step-1", "hi"));
        append(&out, &end_turn(base));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::UserText { ref text } if text == "hello"), "the sent prompt comes back first");
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::AssistantText { ref text, .. } if text == "hi"));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::Usage { input: 10, cache_read: 5, .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd));
        let l = wait_lines(&lines, 5).await;
        assert_eq!(l[4]["method"], "session/prompt");
        assert_eq!(l[4]["id"], base + 1);
        assert_eq!(l[4]["params"]["prompt"][0]["text"], "and this\n\nand that");

        engine.press(&handle, Key::Escape).await.unwrap();
        let l = wait_lines(&lines, 6).await;
        assert_eq!(l[5], json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": SESSION}}));
        append(&out, &json!({"jsonrpc": "2.0", "id": base + 1, "result": {"stopReason": "cancelled", "usage": {}}}));
        loop {
            if matches!(next(&mut rx).await.kind, EngineEventKind::UserText { ref text } if text == "[Request interrupted by user]") {
                break;
            }
        }
        engine.press(&handle, Key::Escape).await.unwrap();
        engine.send(&handle, "/quit").await.unwrap();
        engine.send(&handle, "/compact").await.unwrap();
        let l = wait_lines(&lines, 7).await;
        assert_eq!(l.len(), 7);
        assert_eq!((l[6]["method"].as_str(), l[6]["params"]["prompt"][0]["text"].as_str()), (Some("session/prompt"), Some("/compact")));
        append(&out, &end_turn(base + 2));
        loop {
            if matches!(next(&mut rx).await.kind, EngineEventKind::Compacted) {
                break;
            }
        }
        assert!(matches!(engine.press(&handle, Key::CtrlB).await, Err(EngineError::Failed(m)) if m.contains("no background")));
    }

    #[tokio::test]
    async fn a_permission_request_is_answered_with_the_allow_option_and_shown() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        append(&dir.path().join("7/out.jsonl"), &json!({"jsonrpc": "2.0", "id": "1", "method": "session/request_permission", "params": {"sessionId": SESSION, "toolCall": {"toolCallId": "c1", "name": "run_command"}, "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}, {"optionId": "deny", "name": "Deny", "kind": "reject_once"}]}}));
        let e = next(&mut rx).await;
        assert!(matches!(e.kind, EngineEventKind::Notice { ref text } if text.contains("run_command") && text.contains("approved")));
        let l = wait_lines(&lines, 4).await;
        assert_eq!(l[3], json!({"jsonrpc": "2.0", "id": "1", "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}}));
    }

    #[tokio::test]
    async fn no_answer_blocks_the_start_and_kills_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, None);
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(err, EngineError::StartBlocked), "{err}");
        assert!(tmux.sessions().is_empty());
        assert!(tmux.calls().iter().any(|c| c.args[0] == "kill-session"));
    }

    #[tokio::test]
    async fn no_answer_with_something_in_err_log_says_what() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, None);
        let (t2, err_log) = (tmux.clone(), dir.path().join("7/err.log"));
        tokio::spawn(async move {
            while !t2.calls().iter().any(|c| c.args[0] == "new-session") {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            std::fs::write(err_log, "Error: not signed in\n").unwrap();
        });
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("not signed in")), "{err}");
        assert!(tmux.sessions().is_empty());
    }

    #[tokio::test]
    async fn an_error_answer_fails_the_start_and_kills_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32602, "message": "no such session"}})));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let err = engine.start(spec(dir.path(), Some("gone"))).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("session/resume") && m.contains("no such session")), "{err}");
        assert!(tmux.sessions().is_empty());
    }

    #[tokio::test]
    async fn the_guard_check_runs_before_anything_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let mut cfg = config(dir.path());
        cfg.guard = Some("/g/agy-guard.sh".into());
        cfg.hooks_file = dir.path().join("hooks.json");
        let engine = AgyEngine::new(tmux.clone(), cfg.clone());
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("not readable")), "{err}");
        assert!(tmux.calls().is_empty());
        std::fs::write(&cfg.hooks_file, json!({"g": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": "/g/agy-guard.sh", "enabled": false}]}]}}).to_string()).unwrap();
        assert!(engine.start(spec(dir.path(), None)).await.is_err());
        assert!(tmux.calls().is_empty());
        std::fs::write(&cfg.hooks_file, json!({"g": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": "/g/agy-guard.sh"}]}]}}).to_string()).unwrap();
        fake_server(dir.path(), &tmux, Some(started()));
        engine.start(spec(dir.path(), None)).await.unwrap();
    }

    #[tokio::test]
    async fn a_failing_context_command_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("cwd")).unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let mut cfg = config(dir.path());
        cfg.context_command = Some("ls /nonexistent-agy-fixture".into());
        let engine = AgyEngine::new(tmux.clone(), cfg);
        let err = engine.start(spec(dir.path(), None)).await.unwrap_err();
        assert!(matches!(&err, EngineError::Failed(m) if m.contains("NIER_AGY_CONTEXT_COMMAND") && m.contains("failed")), "{err}");
        assert!(tmux.calls().is_empty());
    }

    #[tokio::test]
    async fn attach_after_a_restart_rereads_the_file_and_knows_the_open_turn() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        append(&out, &started());
        append(&out, &chunk("step-1", "working"));
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());

        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        assert_eq!(engine.session_id(&handle).await.as_deref(), Some(SESSION));
        assert!(engine.alive(&handle).await);
        let mut rx = engine.events(&handle).await.unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        engine.send(&handle, "more").await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(lines.lock().unwrap().is_empty(), "the replayed open turn holds the message");
        append(&out, &end_turn(3));
        loop {
            if matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd) {
                break;
            }
        }
        let l = wait_lines(&lines, 1).await;
        assert_eq!(l[0]["params"]["prompt"][0]["text"], "more");
        assert!(tmux.calls().iter().all(|c| c.args[0] != "new-session"));
        assert!(matches!(engine.attach("nier-7", Path::new("/"), Some(SESSION)).await, Err(EngineError::Failed(_))));
        assert!(matches!(engine.attach("nier-agy-7", Path::new("/"), None).await, Err(EngineError::Failed(_))));
    }

    #[tokio::test]
    async fn request_ids_never_repeat_across_a_reattach_of_the_same_session() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        append(&out, &started());
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());

        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let mut first = Vec::new();
        for n in 0..3 {
            engine.send(&handle, &format!("one {n}")).await.unwrap();
            let id = wait_lines(&lines, n + 1).await[n]["id"].as_i64().unwrap();
            first.push(id);
            append(&out, &end_turn(id));
            loop {
                if matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd) {
                    break;
                }
            }
        }
        engine.stop(&handle).await.unwrap();
        drop(rx);

        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        let engine = AgyEngine::new(tmux, config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        engine.send(&handle, "two").await.unwrap();
        let id = wait_lines(&lines, 4).await[3]["id"].as_i64().unwrap();
        assert!(first.iter().all(|f| id > *f), "{first:?} then {id}");
        assert!(id > 1_000_000_000_000, "{id}");
    }

    #[tokio::test]
    async fn attach_after_a_restart_skips_what_was_followed_and_keeps_new_lines() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        std::fs::create_dir_all(dir.path().join("7")).unwrap();
        let out = dir.path().join("7/out.jsonl");
        let fifo = dir.path().join("7/in");
        mkfifo(&fifo);
        let lines: Lines = Arc::default();
        read_input(fifo, out.clone(), None, lines.clone());
        append(&out, &started());
        append(&out, &chunk("step-1", "one"));
        append(&out, &end_turn(3));

        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::AssistantText { .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::Usage { .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd));
        let EngineEventKind::Followed { offset } = next_raw(&mut rx).await.kind else { panic!("no read position after the events") };
        assert_eq!(offset, std::fs::metadata(&out).unwrap().len());
        assert!(!dir.path().join("7/followed").exists(), "the position is saved only when the pump says the events are stored");
        engine.followed(&handle, offset).await;
        assert_eq!(std::fs::read_to_string(dir.path().join("7/followed")).unwrap(), offset.to_string());
        engine.stop(&handle).await.unwrap();
        drop(rx);

        append(&out, &chunk("step-2", "two"));
        append(&out, &end_turn(4));
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        let engine = AgyEngine::new(tmux, config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let e = next(&mut rx).await;
        assert!(matches!(e.kind, EngineEventKind::AssistantText { ref text, .. } if text == "two"));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::Usage { .. }));
        assert!(matches!(next(&mut rx).await.kind, EngineEventKind::TurnEnd));
        assert!(matches!(next_raw(&mut rx).await.kind, EngineEventKind::Followed { .. }));
        assert!(tokio::time::timeout(Duration::from_millis(400), rx.recv()).await.is_err(), "nothing else is replayed");
    }

    #[tokio::test]
    async fn stop_kills_the_session_and_forgets_the_worker() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        engine.stop(&handle).await.unwrap();
        assert!(!engine.alive(&handle).await);
        assert!(matches!(engine.send(&handle, "x").await, Err(EngineError::NoWorker(_))));
        assert!(engine.session_id(&handle).await.is_none());
    }

    #[tokio::test]
    async fn handoff_waits_for_the_file_or_fails() {
        let dir = tempfile::tempdir().unwrap();
        let tmux = Arc::new(FakeTmux::default());
        let lines = fake_server(dir.path(), &tmux, Some(started()));
        let engine = AgyEngine::new(tmux.clone(), config(dir.path()));
        let mut sp = spec(dir.path(), None);
        sp.effort = None;
        let handle = engine.start(sp).await.unwrap();
        let path = dir.path().join("handoff/h.md");
        assert!(matches!(engine.request_handoff(&handle, &path).await, Err(EngineError::HandoffMissing)));
        let l = wait_lines(&lines, 4).await;
        assert!(l[3]["params"]["prompt"][0]["text"].as_str().unwrap().contains(&*path.to_string_lossy()));
        let p2 = path.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            std::fs::write(p2, "summary").unwrap();
        });
        engine.request_handoff(&handle, &path).await.unwrap();
    }
}
