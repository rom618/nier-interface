use nier::engine::claude_code::tmux::FakeTmux;
use nier::engine::claude_code::{AdapterConfig, ClaudeCodeEngine};
use nier::engine::{Engine, EngineEventKind, WorkerSpec};
use serde_json::json;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

fn config(dir: &std::path::Path) -> AdapterConfig {
    let mut c = AdapterConfig::new("claude".into(), dir.join("projects"), "/opt/nier bin/nier".into(), dir.join("sock"));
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
    assert!(command.contains("/scratch"));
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
    let handle = engine.start(sp.clone()).await.unwrap();
    let session = engine.session_id(&handle).await.unwrap();
    let new = tmux.calls().into_iter().find(|c| c.args[0] == "new-session").unwrap();
    let command = new.args.last().unwrap();
    assert!(command.contains(&format!("--session-id {session}")) && command.contains("--tools ''") && !command.contains("--resume"), "{command}");
    assert!(!tmux.calls().iter().any(|c| c.args[0] == "paste-buffer"), "the question is on the command line");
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
        c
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
