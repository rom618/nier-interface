//! How Nier starts Claude Code on Windows: what a real worker start writes and sets, run as Claude Code would run it.
#![cfg(windows)]
mod common;
use nier::config::{Config, plugin_script_rules, worker_plugin_dirs};
use nier::engine::claude_code::adapter::secret_deny_rules;
use nier::engine::claude_code::termhost::parse::{HostCall, parse};
use nier::engine::claude_code::tmux::FakeTmux;
use nier::engine::claude_code::transcript::project_dir;
use nier::engine::claude_code::{AdapterConfig, ClaudeCodeEngine};
use nier::engine::{Engine, EngineError, WorkerSpec};
use nier::services::pending::{self, AnswerIn};
use nier::services::stream::StreamMsg;
use nier::services::{folder_trust, laposte, stable_exe};
use nier::AppState;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const NIER: &str = env!("CARGO_BIN_EXE_nier");
const PATIENCE: Duration = Duration::from_secs(60);

fn forward(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

struct Worker {
    env: common::Env,
    thread: i64,
    /// The program the settings name, in a folder with a space and an accent.
    exe: PathBuf,
    vars: HashMap<String, String>,
    argv: Vec<String>,
    settings: Value,
}

fn new_session(tmux: &FakeTmux) -> Option<HostCall> {
    let call = tmux.calls().into_iter().find(|c| c.args[0] == "new-session")?;
    Some(parse(&call.args).unwrap())
}

/// A worker created the way the service creates one, with the adapter set up as `nier serve` sets it up.
async fn worker() -> Worker {
    let mut env = common::env().await;
    let config = env.state.config.clone();
    // Claude Code writes its keys with `/`.
    let trusted = forward(env.dir.path());
    std::fs::write(&config.claude_json_path, json!({"projects": {trusted: {"hasTrustDialogAccepted": true}}}).to_string()).unwrap();

    let exe = stable_exe::for_workers(Path::new(NIER), &env.dir.path().join("bin of José"));
    let mut adapter = AdapterConfig::new(config.claude_bin.clone(), config.claude_projects_dir.clone(), config.workers_dir.clone(), exe.clone(), config.socket_path.clone());
    let secrets = [config.client_token_path.clone(), nier::cli::agent_key::default_key_file(), config.gate_secret_file.clone()];
    adapter.deny_rules = secret_deny_rules(&secrets, nier::platform::dirs::home_opt().as_deref());
    adapter.plugin_dirs = worker_plugin_dirs(None, None);
    adapter.plugin_allow = plugin_script_rules(&adapter.plugin_dirs);
    adapter.poll = Duration::from_millis(20);
    adapter.paste_delay = Duration::ZERO;

    let tmux = Arc::new(FakeTmux::default());
    tmux.set_pane("────────\n❯ \n────────\n");
    let engine = Arc::new(ClaudeCodeEngine::new(tmux.clone(), adapter));
    let mut state = AppState::new(env.state.pool.clone(), config.clone(), engine, env.sink.clone());
    state.client_token = env.state.client_token.clone();
    state.disk = env.state.disk.clone();
    env.state = state;
    let thread = env.new_thread("job").await;

    let (watched, projects) = (tmux.clone(), config.claude_projects_dir.clone());
    tokio::spawn(async move {
        loop {
            if let Some(HostCall::New { cwd, argv, .. }) = new_session(&watched) {
                let id = &argv[argv.iter().position(|a| a == "--session-id").unwrap() + 1];
                let dir = project_dir(&projects, Path::new(&cwd));
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join(format!("{id}.jsonl")), "{\"type\":\"mode\"}\n").unwrap();
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let (status, answer) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(status, 200, "{answer}");
    let started = Instant::now();
    let (vars, argv) = loop {
        if let Some(HostCall::New { env: vars, argv, .. }) = new_session(&tmux) {
            break (vars.into_iter().collect::<HashMap<_, _>>(), argv);
        }
        assert!(started.elapsed() < PATIENCE, "no worker was started: {:?}", tmux.calls());
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    while env.state.workers.get(thread).is_none() {
        assert!(started.elapsed() < PATIENCE, "the worker never came up: {:?}", tmux.calls());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let file = &argv[argv.iter().position(|a| a == "--settings").unwrap() + 1];
    let settings = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    Worker { env, thread, exe, vars, argv, settings }
}

async fn internal_socket(state: AppState) {
    let path = state.config.socket_path.clone();
    let served = path.clone();
    tokio::spawn(async move { nier::internal::serve_at(state, &served).await.unwrap() });
    let started = Instant::now();
    while nier::platform::ipc::connect(&path).await.is_err() {
        assert!(started.elapsed() < PATIENCE, "the internal pipe never opened");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Runs `command` with the worker's variables over this process's, `input` on its standard input.
async fn run(mut command: Command, vars: &HashMap<String, String>, input: &str) -> std::process::Output {
    command.envs(vars).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).await.unwrap();
    drop(stdin);
    tokio::time::timeout(PATIENCE, child.wait_with_output()).await.expect("the command did not end").unwrap()
}

#[tokio::test]
async fn a_worker_start_writes_the_windows_settings_and_environment() {
    let w = worker().await;
    let home = nier::platform::dirs::home_opt().unwrap();
    let exe = w.exe.to_str().unwrap();

    assert_eq!(w.settings["hooks"]["PermissionRequest"], json!([{"matcher": "*", "hooks": [{"type": "command", "command": exe, "args": ["hook", "permission"], "timeout": 86400}]}]));
    assert_eq!(w.settings["statusLine"], json!({"type": "command", "command": "nier hook status"}));

    let deny: Vec<&str> = w.settings["permissions"]["deny"].as_array().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
    let native = home.to_str().unwrap().to_string();
    let forward_home = native.replace('\\', "/");
    let posix = format!("/{}{}", forward_home[..1].to_lowercase(), &forward_home[2..]);
    for expected in [
        format!("Read(/{posix}/.config/nier/agent-key)"),
        format!(r"Bash(*{native}\.config\nier\agent-key*)"),
        format!("Bash(*{forward_home}/.config/nier/agent-key*)"),
        format!("Bash(*{posix}/.config/nier/agent-key*)"),
        "Bash(*~/.config/nier/agent-key*)".to_string(),
        "Bash(*$HOME/.config/nier/agent-key*)".to_string(),
        "Bash(*$USERPROFILE/.config/nier/agent-key*)".to_string(),
        format!("Bash(*{native}/.config/nier/agent-key*)"),
        format!(r"PowerShell(*{native}\.config\nier\agent-key*)"),
        format!("PowerShell(*{forward_home}/.config/nier/agent-key*)"),
        r"PowerShell(*~\.config\nier\agent-key*)".to_string(),
        "PowerShell(*~/.config/nier/agent-key*)".to_string(),
        r"PowerShell(*$HOME\.config\nier\agent-key*)".to_string(),
        "PowerShell(*$HOME/.config/nier/agent-key*)".to_string(),
        r"PowerShell(*$env:USERPROFILE\.config\nier\agent-key*)".to_string(),
        "PowerShell(*$env:USERPROFILE/.config/nier/agent-key*)".to_string(),
        "Bash(*.config*nier*agent-key*)".to_string(),
        "PowerShell(*.config*nier*agent-key*)".to_string(),
    ] {
        assert!(deny.contains(&expected.as_str()), "no {expected} in {deny:#?}");
    }
    for secret in ["client-token", "gate-secret"] {
        assert!(deny.iter().any(|r| r.starts_with("Read(//") && r.ends_with(&format!("{secret})"))), "{secret}: {deny:#?}");
        assert!(deny.iter().any(|r| r.starts_with("PowerShell(*") && r.contains(secret)), "{secret}: {deny:#?}");
    }

    let allow: Vec<&str> = w.settings["permissions"]["allow"].as_array().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
    assert!(allow[0].starts_with("Write(//") && allow[0].ends_with("/handoffs/**)") && !allow[0].contains('\\'), "{allow:?}");
    assert_eq!(allow.iter().filter(|r| r.starts_with("Bash(") && r.contains("agent-client.py:*)")).count(), 3, "{allow:?}");
    assert_eq!(allow.iter().filter(|r| r.starts_with("PowerShell(python ") && r.contains("agent-client.py")).count(), 6, "{allow:?}");

    let plugins: Vec<&str> = w.settings["env"]["CLAUDE_CODE_PLUGIN_DIRS"].as_str().unwrap().split(';').collect();
    assert_eq!(plugins.len(), 2, "{plugins:?}");
    assert!(plugins.iter().all(|p| Path::new(p).join(".claude-plugin").join("plugin.json").is_file()), "{plugins:?}");

    assert_eq!(w.argv[0], w.env.state.config.claude_bin);
    assert!(Path::new(&w.argv[0]).is_absolute() && w.argv[0].ends_with(r"\.local\bin\claude.exe"), "{}", w.argv[0]);
    let path = &w.vars["PATH"];
    let exe_dir = w.exe.parent().unwrap().to_str().unwrap();
    assert_eq!(path.split(';').next(), Some(exe_dir));
    assert!(path.to_lowercase().contains(r"\system32"), "the user's own PATH is missing: {path}");
    assert_eq!(w.vars["TERM"], "xterm-256color");
    assert_eq!(Path::new(&w.vars["XDG_RUNTIME_DIR"]).join("cache-keepalive-fork"), nier::config::warm_dir());
}

#[tokio::test]
async fn the_permission_hook_runs_as_declared_from_a_folder_with_a_space_and_an_accent() {
    let w = worker().await;
    internal_socket(w.env.state.clone()).await;
    let folder = w.env.dir.path().join("Ünï projects");
    std::fs::create_dir_all(&folder).unwrap();
    let hook = &w.settings["hooks"]["PermissionRequest"][0]["hooks"][0];
    let mut command = Command::new(hook["command"].as_str().unwrap());
    command.args(hook["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap())).current_dir(&folder);
    let vars = w.vars.clone();
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "dir"}, "session_id": "s"}).to_string();
    let ran = tokio::spawn(async move { run(command, &vars, &payload).await });
    let started = Instant::now();
    let id: i64 = loop {
        if let Some(id) = sqlx::query_scalar("SELECT id FROM pending WHERE answered IS NULL").fetch_optional(&w.env.state.pool).await.unwrap() {
            break id;
        }
        assert!(!ran.is_finished() && started.elapsed() < PATIENCE, "no permission was asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    pending::answer(&w.env.state, id, AnswerIn { allow: Some(true), choice: None, text: None, answers: None }, "sess").await.unwrap();
    let out = ran.await.unwrap();
    let decision: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"));
    assert_eq!(decision["hookSpecificOutput"]["decision"]["behavior"], "allow", "{decision}");
}

#[tokio::test]
async fn the_status_command_runs_through_git_bash_and_windows_powershell_with_the_path_given() {
    let w = worker().await;
    internal_socket(w.env.state.clone()).await;
    let status = w.settings["statusLine"]["command"].as_str().unwrap();
    let bash = PathBuf::from(std::env::var_os("ProgramFiles").unwrap()).join(r"Git\bin\bash.exe");
    let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    for (shell, args, model) in [(bash, vec!["-c"], "claude-from-bash"), (powershell, vec!["-NoProfile", "-NonInteractive", "-Command"], "claude-from-powershell")] {
        let mut updates = w.env.state.bus.subscribe();
        let mut command = Command::new(&shell);
        command.args(args).arg(status).current_dir(w.env.dir.path());
        let out = run(command, &w.vars, &json!({"model": {"id": model}}).to_string()).await;
        assert!(out.status.success(), "{}: {out:?}", shell.display());
        let seen = tokio::time::timeout(PATIENCE, async {
            loop {
                if let Ok(StreamMsg::WorkerMeta { thread_id, meta }) = updates.recv().await
                    && thread_id == w.thread
                    && meta.model_id == model
                {
                    return;
                }
            }
        })
        .await;
        assert!(seen.is_ok(), "{} did not reach Nier: {out:?}", shell.display());
    }
}

#[tokio::test]
async fn a_cmd_script_is_refused_as_claude_before_anything_starts() {
    let dir = tempfile::tempdir().unwrap();
    let tmux = Arc::new(FakeTmux::default());
    let script = dir.path().join("claude.cmd").to_string_lossy().into_owned();
    let engine = ClaudeCodeEngine::new(tmux.clone(), AdapterConfig::new(script, dir.path().join("p"), dir.path().join("w"), NIER.into(), dir.path().join("s")));
    let spec = WorkerSpec { effort: None, name: "nier-1".into(), cwd: dir.path().into(), model: "m".into(), perm_mode: "auto".into(), env: vec![], settings_dir: dir.path().join("w1"), bootstrap: None, extra_dirs: vec![], allow_rules: vec![], resume: None, ephemeral: false };
    let refused = engine.start(spec).await.unwrap_err();
    assert!(matches!(&refused, EngineError::Failed(why) if why.contains("claude.exe")), "{refused:?}");
    assert!(tmux.calls().is_empty());
}

/// A Nier as `nier serve` configures it on this system, as far as engines go.
async fn served() -> common::Env {
    let windows = Config::from_env().claude_code_only;
    assert!(windows, "a Windows Nier offers Claude Code only");
    common::env_with(|c| c.claude_code_only = windows).await
}

#[tokio::test]
async fn only_claude_code_is_offered_and_every_way_to_another_engine_says_why() {
    let env = served().await;
    let (_, engines) = env.call("GET", "/api/engines", None).await;
    assert_eq!(engines.as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect::<Vec<_>>(), ["claude-code"]);
    let thread = env.new_thread("job").await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let topic = topics.as_array().unwrap().iter().find(|t| t["name"] == "job").unwrap()["id"].as_i64().unwrap();
    for (engine, label) in [("pi", "pi"), ("codex", "Codex"), ("agy", "Antigravity")] {
        let why = format!("{label} is not available in Nier on Windows yet");
        let routes = [
            ("/api/topics".to_string(), json!({"name": format!("on-{engine}"), "kind": "task", "engine": engine})),
            (format!("/api/topics/{topic}/engine"), json!({"engine": engine})),
            (format!("/api/threads/{thread}/engine"), json!({"engine": engine})),
        ];
        for (route, body) in routes {
            let (status, answer) = env.call("POST", &route, Some(body)).await;
            assert_eq!((status.as_u16(), answer["error"].as_str()), (400, Some(why.as_str())), "{route}: {answer}");
        }
    }
    // A thread brought from a Linux Nier keeps its engine, and does not start.
    nier::db::topics::set_thread_engine(&env.state.pool, thread, "agy", 1).await.unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    let mut events = Vec::new();
    for _ in 0..400 {
        events = env.events(thread).await;
        if events.iter().any(|e| e.to_string().contains("Antigravity is not available in Nier on Windows yet")) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(events.iter().any(|e| e.to_string().contains("Antigravity is not available in Nier on Windows yet")), "{events:#?}");
    assert!(env.engine.sent("nier-agy-1").is_empty() && env.engine.sent("nier-1").is_empty());
}

#[tokio::test]
async fn la_poste_stays_off_with_its_reason_even_when_asked_for() {
    let home = tempfile::tempdir().unwrap();
    let env = common::env_with(|c| c.laposte = nier::config::parse_laposte(Some("on"), None, home.path()).unwrap()).await;
    assert!(env.state.config.laposte.is_some());
    assert!(laposte::spawn(&env.state).is_none(), "nothing runs, so nothing retries");
    let why = "La Poste is not available in Nier on Windows yet";
    let (_, status) = env.call("GET", "/api/laposte", None).await;
    assert_eq!(status, json!({"state": "off", "detail": why}));
    let (status, answer) = env.call("GET", "/api/laposte/people", None).await;
    assert_eq!((status.as_u16(), answer["error"].as_str()), (409, Some(why)), "{answer}");
}

#[test]
fn a_trusted_folder_is_recognised_and_written_in_both_spellings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("claude.json");
    let (known, added) = (dir.path().join("Known"), dir.path().join("Added"));
    std::fs::write(&file, json!({"projects": {forward(&known): {"hasTrustDialogAccepted": true}, forward(&added).to_uppercase(): {"hasTrustDialogAccepted": true}}}).to_string()).unwrap();
    assert_eq!(folder_trust::missing(&file, &[&known, &known.join("sub")]).unwrap(), Vec::<String>::new());
    assert_eq!(folder_trust::missing(&file, &[&added]).unwrap(), [added.to_string_lossy().into_owned()]);
    folder_trust::ensure(&file, added.to_str().unwrap(), false, Duration::ZERO).unwrap();
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    for spelling in [added.to_string_lossy().into_owned(), forward(&added)] {
        assert_eq!(written["projects"][&spelling]["hasTrustDialogAccepted"], true, "{spelling}: {written}");
    }
}
