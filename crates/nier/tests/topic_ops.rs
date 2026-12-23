use nier::engine::Engine;
mod common;
use nier::engine::EngineEventKind;
use serde_json::json;

async fn wait_worker(env: &common::Env, name: &str) {
    for _ in 0..200 {
        if env.engine.spec(name).is_some() && env.engine.live_names().await.contains(&name.to_string()) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("worker {name} never started");
}

async fn warm_topic(env: &common::Env) -> (i64, i64) {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let (topic, thread) = (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap());
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    (topic, thread)
}

#[tokio::test]
async fn effort_on_an_idle_worker_restarts_it_on_the_same_session() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"effort": "high"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str(), v["effort"].as_str()), (200, Some("now"), Some("high")));
    wait_worker(&env, "nier-2").await;
    let spec = env.engine.spec("nier-2").unwrap();
    assert_eq!(spec.effort.as_deref(), Some("high"));
    assert_eq!(spec.resume.unwrap().session, "session-nier-1");
    assert_eq!(spec.bootstrap, None);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let t = &list[0]["threads"][0];
    assert_eq!((t["effort"].as_str(), t["effort_effective"].as_str(), t["model_effective"].as_str()), (Some("high"), Some("high"), Some("opus")));
    let (_, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"effort": null}))).await;
    assert_eq!(v["effort"], json!(null));
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["threads"][0]["effort_effective"], "medium");
}

#[tokio::test]
async fn model_and_effort_values_are_checked_and_unknown_topics_are_404() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    for body in [json!({"effort": "ultra"}), json!({"model": "gpt-5"})] {
        let (s, _) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(body)).await;
        assert_eq!(s, 400);
    }
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("next_start")));
    assert_eq!(env.engine.names(), vec!["nier-1".to_string()]);
    let (s, _) = env.call("POST", "/api/threads/999/model", Some(json!({"effort": "low"}))).await;
    assert_eq!(s, 404);
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "sonnet"}))).await;
    assert_eq!((s.as_u16(), v["model"].as_str()), (200, Some("sonnet")));
    wait_worker(&env, "nier-2").await;
    assert_eq!(env.engine.spec("nier-2").unwrap().model, "sonnet");
}

#[tokio::test]
async fn a_busy_worker_restarts_after_its_turn() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "t".into(), name: "Bash".into(), input: json!({}) });
    env.wait_events(thread, 3).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "haiku"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("after_turn")));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(env.engine.names(), vec!["nier-1".to_string()]);
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "t".into(), content: "x".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::AssistantText { text: "done".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    wait_worker(&env, "nier-2").await;
    let spec = env.engine.spec("nier-2").unwrap();
    assert_eq!(spec.model, "haiku");
    assert_eq!(spec.resume.unwrap().session, "session-nier-1");
}

#[tokio::test]
async fn mode_change_keeps_the_context() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "plan"}))).await;
    assert_eq!(s, 200);
    wait_worker(&env, "nier-2").await;
    assert!(env.engine.sent("nier-1").iter().all(|t| !t.contains("[nier-internal] handoff")));
    assert!(env.engine.spec("nier-2").unwrap().resume.is_some());
}

#[tokio::test]
async fn mode_change_restarts_the_worker_with_the_new_mode_when_idle() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let (topic, thread) = (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap());
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    assert_eq!(env.engine.spec("nier-1").unwrap().perm_mode, "auto");
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "weird"}))).await;
    assert_eq!(s, 400);
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "t".into(), name: "Bash".into(), input: json!({}) });
    env.wait_events(thread, 3).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "accept edits"}))).await;
    assert_eq!(s, 409);
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "t".into(), content: "x".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::AssistantText { text: "ok".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.wait_events(thread, 5).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "accept edits"}))).await;
    assert_eq!((s.as_u16(), v["mode"].as_str()), (200, Some("accept edits")));
    wait_worker(&env, "nier-2").await;
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["perm_mode"], "accept edits");
    let spec = env.engine.spec("nier-2").unwrap();
    assert_eq!(spec.perm_mode, "acceptEdits");
    assert_eq!(spec.resume.unwrap().session, "session-nier-1");
    let (s, _) = env.call("POST", "/api/threads/999/mode", Some(json!({"mode": "plan"}))).await;
    assert_eq!(s, 404);
    let _ = topic;
}

#[tokio::test]
async fn engine_route_knows_claude_code_pi_and_codex() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    assert_eq!(t["threads"][0]["engine"], "claude-code");
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "claude-code"}))).await;
    assert_eq!((s.as_u16(), v["engine"].as_str(), v["auto"].as_bool()), (200, Some("claude-code"), Some(false)));
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s.as_u16(), v["engine"].as_str(), v["applies"].as_str(), v["auto"].as_bool()), (200, Some("pi"), Some("next_start"), Some(true)));
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "codex"}))).await;
    assert_eq!((s.as_u16(), v["engine"].as_str(), v["applies"].as_str(), v["auto"].as_bool()), (200, Some("codex"), Some("next_start"), Some(true)));
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "gemini"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", "/api/threads/999/engine", Some(json!({"engine": "claude-code"}))).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_real_engine_change_tells_the_clients_to_reload_topics() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let mut rx = env.state.bus.subscribe();
    let topics_sent = |rx: &mut tokio::sync::broadcast::Receiver<nier::services::stream::StreamMsg>| std::iter::from_fn(|| rx.try_recv().ok()).filter(|m| matches!(m, nier::services::stream::StreamMsg::Topics)).count();
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!(s, 200);
    assert_eq!(topics_sent(&mut rx), 1);
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!(s, 200);
    assert_eq!(topics_sent(&mut rx), 0);
}

#[tokio::test]
async fn file_list_walks_folder_skips_hidden_and_respects_gitignore() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let folder = env.topic_folder("job").await;
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::create_dir_all(folder.join("node_modules/x")).unwrap();
    std::fs::create_dir_all(folder.join(".hidden")).unwrap();
    for f in ["README.md", "src/main.rs", "src/readme_notes.md", "node_modules/x/readme.md", ".hidden/readme.md"] {
        std::fs::write(folder.join(f), "x").unwrap();
    }
    let (s, v) = env.call("GET", &format!("/api/topics/{id}/files?q=readme"), None).await;
    assert_eq!(s, 200);
    assert_eq!(v, json!(["README.md", "src/readme_notes.md"]));
    let (_, all) = env.call("GET", &format!("/api/topics/{id}/files"), None).await;
    assert_eq!(all.as_array().unwrap().len(), 3);

    let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&folder).args(args).output().unwrap();
    git(&["init", "-q"]);
    std::fs::write(folder.join(".gitignore"), "secret.txt\n").unwrap();
    std::fs::write(folder.join("secret.txt"), "x").unwrap();
    std::fs::write(folder.join("public.txt"), "x").unwrap();
    let (_, v) = env.call("GET", &format!("/api/topics/{id}/files?q=txt"), None).await;
    assert_eq!(v, json!(["public.txt"]));
    let (s, _) = env.call("GET", "/api/topics/999/files", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_pi_thread_starts_a_pi_named_worker() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s.as_u16(), v["engine"].as_str()), (200, Some("pi")));
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    assert_eq!(env.engine.names(), vec!["nier-pi-1".to_string()]);
}

#[tokio::test]
async fn a_codex_thread_starts_a_codex_named_worker() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "codex"}))).await;
    assert_eq!((s.as_u16(), v["engine"].as_str()), (200, Some("codex")));
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    assert_eq!(env.engine.names(), vec!["nier-codex-1".to_string()]);
    let spec = env.engine.spec("nier-codex-1").unwrap();
    assert_eq!(spec.perm_mode, "auto");
    assert!(!spec.bootstrap.unwrap().contains("ToolSearch"));
    assert_eq!(notices(env.events(thread).await, &nier::services::topic_ops::unchecked_notice("Codex")), 1);
}

#[tokio::test]
async fn codex_compact_is_sent_as_a_command() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    set_thread_engine(&env, thread, "codex").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/command"), Some(json!({"name": "compact", "arg": "the middle"}))).await;
    assert_eq!(s, 200);
    assert!(env.wait_sent("nier-codex-1", 2).await.iter().any(|m| m == "/compact the middle"));
}

#[tokio::test]
async fn an_agy_conversation_runs_in_auto_with_the_unchecked_notice_or_the_guard_one() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    set_thread_engine(&env, thread, "agy").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    assert_eq!(env.engine.names(), vec!["nier-agy-1".to_string()]);
    assert_eq!(env.engine.spec("nier-agy-1").unwrap().perm_mode, "auto");
    assert_eq!(notices(env.events(thread).await, &nier::services::topic_ops::unchecked_notice("Antigravity")), 1);

    let env = common::env_with(|c| c.agy_guard = Some("/g/agy-guard.sh".into())).await;
    let thread = env.new_thread("job").await;
    set_thread_engine(&env, thread, "agy").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    assert_eq!(notices(env.events(thread).await, &nier::services::topic_ops::guarded_notice("Antigravity")), 1);
}

#[tokio::test]
async fn engines_list_their_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    let agy = fake_models(dir.path(), "Fetching available models...\ngemini-4-neon-medium\tGemini 4 Neon (Medium)\ngemini-4-hydrogen-high\tGemini 4 Hydrogen (High) (gemini-4-hydrogen-high)").remove(0);
    let env = common::env_with(|c| c.agy_bin = agy).await;
    let (s, v) = env.call("GET", "/api/engines", None).await;
    assert_eq!(s, 200);
    let names: Vec<&str> = v.as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["claude-code", "pi", "codex", "agy"]);
    let caps = |i: usize| v[i]["capabilities"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect::<Vec<_>>();
    for cap in ["resume", "fork", "compact", "background", "tasks", "forms", "statusline", "permission_hold", "permission_modes", "warming", "models", "effort", "session_id"] {
        assert!(caps(0).contains(&cap.to_string()), "{cap}");
    }
    assert_eq!(caps(1), ["session_id", "models", "effort", "steer", "jump"]);
    assert_eq!(caps(2), ["session_id", "resume", "compact", "models", "effort", "steer"]);
    assert_eq!(caps(3), ["session_id", "resume", "compact", "models", "effort", "steps"]);
    assert_eq!((v[3]["label"].as_str(), v[3]["default_model"].as_str(), v[3]["default_effort"].as_str()), (Some("Antigravity"), Some("gemini-4-neon"), Some("medium")));
    assert_eq!(v[3]["efforts"], json!(["low", "medium", "high", "xhigh"]));
    assert_eq!(v[3]["models"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect::<Vec<_>>(), ["gemini-4-neon", "gemini-4-hydrogen"]);
}

fn fake_models(dir: &std::path::Path, body: &str) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("concierge-models");
    std::fs::write(&script, format!("#!/bin/sh\necho run >> {0}/runs\ncat <<'EOF'\n{body}\nEOF\n", dir.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    vec![script.display().to_string()]
}

const PI_LIST: &str = r#"[{"tool":"pi","models":[{"model":"astra","label":"GPT Astra (gpt-6.2-astra)","provider":"ccflare-codex","window":null},{"model":"gpt-6.2-astra","label":"gpt-6.2-astra","provider":"ccflare-codex","window":null}]}]"#;

fn runs(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(dir.join("runs")).unwrap_or_default().lines().count()
}

#[tokio::test]
async fn engines_list_labels_models_and_efforts() {
    let dir = tempfile::tempdir().unwrap();
    let command = fake_models(dir.path(), PI_LIST);
    let env = common::env_with(|c| {
        c.models_command = command;
        c.pi_model = Some("ccflare-codex/astra".into());
    })
    .await;
    let (_, v) = env.call("GET", "/api/engines", None).await;
    let claude = &v[0];
    assert_eq!((claude["label"].as_str(), claude["default_model"].as_str(), claude["default_effort"].as_str()), (Some("Claude Code"), Some("opus"), Some("medium")));
    let ids: Vec<&str> = claude["models"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids[..4], ["opus", "sonnet", "haiku", "fable"]);
    assert_eq!(claude["models"][0]["group"], "main");
    assert_eq!(claude["models"][4]["group"], "older");
    assert_eq!(claude["efforts"], json!(["low", "medium", "high", "xhigh", "max"]));
    assert_eq!(claude["models_error"], json!(null));
    let pi = &v[1];
    assert_eq!((pi["label"].as_str(), pi["default_model"].as_str()), (Some("pi"), Some("ccflare-codex/astra")));
    let ids: Vec<&str> = pi["models"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["ccflare-codex/astra", "ccflare-codex/gpt-6.2-astra"]);
    assert_eq!(pi["models"][0]["provider"], "ccflare-codex");
    assert_eq!(pi["efforts"], json!(["off", "minimal", "low", "medium", "high", "xhigh", "max"]));
    let codex = &v[2];
    assert_eq!((codex["label"].as_str(), codex["default_model"].as_str()), (Some("Codex"), None));
    assert_eq!(codex["efforts"], json!(["low", "medium", "high", "xhigh", "max", "ultra"]));
    assert_eq!(runs(dir.path()), 2, "one run per engine with models");
}

#[tokio::test]
async fn a_model_outside_the_engine_list_is_400() {
    let dir = tempfile::tempdir().unwrap();
    let command = fake_models(dir.path(), PI_LIST);
    let env = common::env_with(|c| c.models_command = command).await;
    let (_, thread) = warm_topic(&env).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "gpt-5"}))).await;
    assert_eq!(s, 400);
    sqlx::query("UPDATE threads SET engine = 'pi' WHERE id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "ccflare-codex/nope"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "ccflare-codex/astra"}))).await;
    assert_eq!(s, 200);
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"effort": "xhigh"}))).await;
    assert_eq!(s, 200);
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"effort": "ultra"}))).await;
    assert_eq!(s, 400);
    assert_eq!(runs(dir.path()), 1, "the list is cached");
}

#[tokio::test]
async fn a_failing_models_command_is_reported_and_kept_for_five_minutes() {
    let env = common::env().await;
    let (_, v) = env.call("GET", "/api/engines", None).await;
    assert_eq!(v[0]["models_error"], json!(null));
    let dir = tempfile::tempdir().unwrap();
    let command = fake_models(dir.path(), "oops");
    let env = common::env_with(|c| c.models_command = command).await;
    let (_, thread) = warm_topic(&env).await;
    sqlx::query("UPDATE threads SET engine = 'pi' WHERE id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "x"}))).await;
    assert_eq!(s, 500);
    assert!(v["error"].as_str().unwrap_or_default().contains("not JSON"), "{v}");
    env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "x"}))).await;
    assert_eq!(runs(dir.path()), 1, "a failed list is kept for five minutes");
    let slot = env.state.models.lock().await.get("pi").unwrap().clone();
    slot.lock().await.as_mut().unwrap().0 -= std::time::Duration::from_secs(301);
    env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "x"}))).await;
    assert_eq!(runs(dir.path()), 2, "after five minutes the list is read again");
    env.call("GET", "/api/engines?refresh=true", None).await;
    let after_refresh = runs(dir.path());
    assert!(after_refresh > 2, "the refresh reads the kept failure again");
    env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "x"}))).await;
    assert_eq!(runs(dir.path()), after_refresh, "the failure read by the refresh is kept again");
}

#[tokio::test]
async fn a_failed_models_list_is_kept_for_five_minutes_and_the_refresh_reads_again() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("agy");
    let body = format!("#!/bin/sh\nif [ ! -e {0}/seen ]; then touch {0}/seen; exit 1; fi\nprintf 'gemini-4-neon-medium\\tGemini 4 Neon (Medium)\\n'\n", dir.path().display());
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let env = common::env_with(|c| c.agy_bin = script.display().to_string()).await;
    let (_, v) = env.call("GET", "/api/engines", None).await;
    assert!(v[3]["models_error"].is_string(), "{}", v[3]);
    let (_, v) = env.call("GET", "/api/engines", None).await;
    assert!(v[3]["models_error"].is_string(), "{}", v[3]);
    let (_, v) = env.call("GET", "/api/engines?refresh=true", None).await;
    assert_eq!((v[3]["models_error"].clone(), v[3]["models"][0]["id"].as_str()), (json!(null), Some("gemini-4-neon")));
}

#[tokio::test]
async fn a_slow_engine_listing_its_models_does_not_block_a_cached_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("agy");
    std::fs::write(&script, "#!/bin/sh\nsleep 5\nprintf 'gemini-4-neon-medium\\tGemini 4 Neon (Medium)\\n'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let models = fake_models(dir.path(), PI_LIST);
    let env = common::env_with(|c| {
        c.agy_bin = script.display().to_string();
        c.models_command = models;
    })
    .await;
    nier::services::models::list(&env.state, "pi", false).await.unwrap();
    let slow = tokio::spawn({
        let state = env.state.clone();
        async move { nier::services::models::list(&state, "agy", false).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let started = std::time::Instant::now();
    nier::services::models::list(&env.state, "pi", false).await.unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    assert!(!slow.is_finished());
    slow.await.unwrap().unwrap();
}

#[tokio::test]
async fn model_is_per_thread() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let topic = t["id"].as_i64().unwrap();
    let first = t["threads"][0]["id"].as_i64().unwrap();
    let second = nier::db::topics::insert_thread(&env.state.pool, topic, None, "other", 0, "claude-code", nier::db::now_ms()).await.unwrap().id;
    let (s, v) = env.call("POST", &format!("/api/threads/{first}/model"), Some(json!({"model": "haiku"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("next_start")));
    for t in [first, second] {
        env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    }
    env.wait_events(first, 2).await;
    env.wait_events(second, 2).await;
    let mut models: Vec<String> = env.engine.names().iter().map(|n| env.engine.spec(n).unwrap().model).collect();
    models.sort();
    assert_eq!(models, ["haiku", "opus"]);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let by_id = |id: i64| list[0]["threads"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
    assert_eq!((by_id(first)["model_effective"].as_str(), by_id(second)["model_effective"].as_str(), by_id(second)["model"].as_str()), (Some("haiku"), Some("opus"), None));
}

fn notices(events: Vec<serde_json::Value>, text: &str) -> usize {
    events.iter().filter(|e| e["kind"] == "notice" && e["body"]["text"] == text).count()
}

#[tokio::test]
async fn a_pi_thread_runs_in_auto_whatever_the_topic_mode() {
    let dir = tempfile::tempdir().unwrap();
    let command = fake_models(dir.path(), PI_LIST);
    let env = common::env_with(|c| c.models_command = command).await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "plan"}))).await;
    assert_eq!((s.as_u16(), v["mode"].as_str(), v["effective"].as_str()), (200, Some("plan"), Some("auto")), "{v}");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["perm_mode"], "plan");
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    assert_eq!(env.engine.spec("nier-pi-1").unwrap().perm_mode, "auto");
    let text = nier::services::topic_ops::unchecked_notice("pi");
    assert_eq!(notices(env.events(thread).await, &text), 1);
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "default"}))).await;
    assert_eq!((s.as_u16(), v["effective"].as_str()), (200, Some("auto")));
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["perm_mode"], "default");
    assert_eq!(env.engine.names(), vec!["nier-pi-1".to_string()], "a mode change does not restart a pi worker");
}

#[tokio::test]
async fn a_pi_model_and_effort_reach_the_worker_and_restart_it() {
    let dir = tempfile::tempdir().unwrap();
    let command = fake_models(dir.path(), PI_LIST);
    let env = common::env_with(|c| c.models_command = command).await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "ccflare-codex/astra", "effort": "high"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("next_start")), "{v}");
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    let spec = env.engine.spec("nier-pi-1").unwrap();
    assert_eq!((spec.model.as_str(), spec.effort.as_deref()), ("ccflare-codex/astra", Some("high")));
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"effort": "low"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("now")), "{v}");
    assert!(env.engine.sent("nier-pi-1").iter().any(|t| t.contains("handoff")), "pi has no resume: the worker is relieved");
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"effort": "ultra"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": null, "effort": null}))).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn two_threads_of_one_topic_run_two_engines() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let (topic, first) = (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap());
    let second = nier::db::topics::insert_thread(&env.state.pool, topic, None, "second", 0, "claude-code", 1).await.unwrap();
    assert_eq!(second.engine, "claude-code");
    env.call("POST", &format!("/api/threads/{}/engine", second.id), Some(json!({"engine": "pi"}))).await;
    env.call("POST", &format!("/api/threads/{first}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(first, 2).await;
    env.call("POST", &format!("/api/threads/{}/messages", second.id), Some(json!({"text": "hi"}))).await;
    env.wait_events(second.id, 2).await;
    wait_worker(&env, "nier-1").await;
    wait_worker(&env, "nier-pi-2").await;
    assert_eq!(env.engine.live_names().await.len(), 2);
    let first_row = nier::db::topics::get_thread(&env.state.pool, first).await.unwrap().unwrap();
    assert_eq!(first_row.engine, "claude-code");
}

#[tokio::test]
async fn moving_a_thread_keeps_its_engine() {
    let env = common::env().await;
    let (_, a) = env.call("POST", "/api/topics", Some(json!({"name": "a", "kind": "task"}))).await;
    let (_, b) = env.call("POST", "/api/topics", Some(json!({"name": "b", "kind": "task"}))).await;
    let (topic_a, tb) = (a["id"].as_i64().unwrap(), b["id"].as_i64().unwrap());
    let ta = nier::db::topics::insert_thread(&env.state.pool, topic_a, None, "second", 0, "claude-code", 1).await.unwrap().id;
    env.call("POST", &format!("/api/threads/{ta}/engine"), Some(json!({"engine": "pi"}))).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{ta}/move"), Some(json!({"topic_id": tb, "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let row = nier::db::topics::get_thread(&env.state.pool, ta).await.unwrap().unwrap();
    assert_eq!((row.topic_id, row.engine.as_str()), (tb, "pi"));
}

#[tokio::test]
async fn compact_is_refused_on_an_engine_without_it() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/command"), Some(json!({"name": "compact"}))).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("pi cannot compact a conversation")));
    let boot = &env.engine.sent("nier-pi-1")[0];
    assert!(!boot.contains("ToolSearch"), "{boot}");
}

#[tokio::test]
async fn snapshot_has_an_estimate_before_the_first_status() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"effort": "high", "model": "sonnet[1m]"}))).await;
    wait_worker(&env, "nier-2").await;
    let (s, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(s, 200);
    let meta = snap.as_object().unwrap().values().next().unwrap()["meta"].clone();
    assert_eq!(meta["source"], "estimate");
    assert_eq!(meta["effort"], "high");
    assert_eq!(meta["model_id"], "sonnet[1m]");
    assert_eq!(meta["ctx_size"], 1_000_000);
    assert_eq!(meta["ctx_used"], 0);
}

#[tokio::test]
async fn without_a_status_line_each_usage_streams_an_estimate_from_the_transcript() {
    let env = common::env().await;
    let mut rx = env.state.bus.subscribe();
    let (_, thread) = warm_topic(&env).await;
    let (id, meta) = loop {
        match tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.expect("the stream got no meta").unwrap() {
            nier::services::stream::StreamMsg::WorkerMeta { thread_id, meta } => break (thread_id, meta),
            _ => continue,
        }
    };
    assert_eq!((id, meta.source.as_str(), meta.model_id.as_str(), meta.ctx_used, meta.ctx_size), (thread, "estimate", "fake", 15, 1_000_000));
}

#[tokio::test]
async fn without_a_status_line_the_cache_is_warm_for_an_hour_after_the_last_model_call() {
    let env = common::env().await;
    let mut rx = env.state.bus.subscribe();
    let before = nier::db::now_ms();
    let (_, thread) = warm_topic(&env).await;
    let meta = loop {
        match tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.expect("the stream got no meta").unwrap() {
            nier::services::stream::StreamMsg::WorkerMeta { thread_id, meta } if thread_id == thread => break meta,
            _ => continue,
        }
    };
    let hour = 3600 * 1000;
    let until = meta.cache_until.expect("an estimate after a model call has a cache expiry");
    assert!(meta.cache_warm);
    assert!((before + hour..=nier::db::now_ms() + hour).contains(&until), "{until}");
    assert_eq!(meta.cache_expires_at, Some(until));
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert!(snap[thread.to_string()]["meta"]["cache_until"].as_i64().unwrap() >= until);
}

async fn meta_of_model(rx: &mut tokio::sync::broadcast::Receiver<nier::services::stream::StreamMsg>, thread: i64, model: &str) -> nier::services::live::WorkerMeta {
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.expect("the stream got no meta").unwrap() {
            nier::services::stream::StreamMsg::WorkerMeta { thread_id, meta } if thread_id == thread && meta.model_id.starts_with(model) => break meta,
            _ => continue,
        }
    }
}

#[tokio::test]
async fn the_estimate_uses_the_window_claude_code_gives_the_model() {
    let env = common::env().await;
    let mut rx = env.state.bus.subscribe();
    let (_, thread) = warm_topic(&env).await;
    env.engine.push("nier-1", EngineEventKind::Usage { model: "claude-haiku-5-5".into(), input: 2, cache_write: 100, cache_read: 119_898, output: 5, message_id: "m-h".into() });
    let meta = meta_of_model(&mut rx, thread, "claude-haiku").await;
    assert_eq!((meta.ctx_used, meta.ctx_size, meta.ctx_pct), (120_000, 1_000_000, 12.0));
    env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "opus[1m]"}))).await;
    wait_worker(&env, "nier-2").await;
    env.engine.push("nier-2", EngineEventKind::Usage { model: "claude-opus-4-6".into(), input: 0, cache_write: 0, cache_read: 300_000, output: 5, message_id: "m-o".into() });
    let meta = meta_of_model(&mut rx, thread, "claude-opus").await;
    assert_eq!((meta.model_id.as_str(), meta.ctx_size, meta.ctx_pct), ("claude-opus-4-6[1m]", 1_000_000, 30.0));
}

#[tokio::test]
async fn a_context_window_from_the_engine_replaces_the_table_and_a_notice_is_a_visible_event() {
    let env = common::env().await;
    let mut rx = env.state.bus.subscribe();
    let (_, thread) = warm_topic(&env).await;
    env.engine.push("nier-1", EngineEventKind::Notice { text: "Codex: usage limit".into() });
    env.engine.push("nier-1", EngineEventKind::Usage { model: "gpt-6-astra".into(), input: 1000, cache_write: 0, cache_read: 0, output: 5, message_id: "m-c".into() });
    env.engine.push("nier-1", EngineEventKind::ContextWindow { tokens: 272_000 });
    let meta = loop {
        let m = meta_of_model(&mut rx, thread, "gpt-6").await;
        if m.ctx_size == 272_000 {
            break m;
        }
    };
    assert_eq!((meta.ctx_used, meta.ctx_pct), (1000, 0.0));
    let (_, events) = env.call("GET", &format!("/api/threads/{thread}/events"), None).await;
    let notice = events.as_array().unwrap().iter().find(|e| e["kind"] == "notice" && e["body"]["text"] == "Codex: usage limit").expect("notice event");
    assert_eq!(notice["role"], "system");
}

async fn allowed_always(env: &common::Env, thread: i64, command: &str) {
    let worker_id: i64 = sqlx::query_scalar("SELECT id FROM workers WHERE thread_id = ? ORDER BY id DESC LIMIT 1").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    let state = env.state.clone();
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": command}, "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": format!("{command}:*")}], "behavior": "allow", "destination": "localSettings"}]});
    let held = tokio::spawn(async move { nier::services::pending::hold_permission(&state, thread, worker_id, payload).await.unwrap() });
    let mut id = 0;
    for _ in 0..200 {
        let (_, list) = env.call("GET", "/api/items", None).await;
        if let Some(i) = list.as_array().and_then(|l| l.first()) {
            id = i["id"].as_i64().unwrap();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let (s, _) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "allow_always"}))).await;
    assert_eq!(s, 200);
    assert!(held.await.unwrap().allow);
}

#[tokio::test]
async fn allow_always_rules_reach_the_next_worker_settings() {
    let env = common::env().await;
    let (topic, thread) = warm_topic(&env).await;
    allowed_always(&env, thread, "cargo test").await;
    let (s, v) = env.call("GET", &format!("/api/topics/{topic}/permissions"), None).await;
    assert_eq!((s.as_u16(), v["mode"].as_str()), (200, Some("auto")));
    assert_eq!(v["rules"][0]["rule"], "Bash(cargo test:*)");
    allowed_always(&env, thread, "cargo test").await;
    let (_, v) = env.call("GET", &format!("/api/topics/{topic}/permissions"), None).await;
    assert_eq!(v["rules"].as_array().unwrap().len(), 1, "the same rule is stored once");
    env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"effort": "high"}))).await;
    wait_worker(&env, "nier-2").await;
    assert_eq!(env.engine.spec("nier-2").unwrap().allow_rules, vec!["Bash(cargo test:*)".to_string()]);
}

#[tokio::test]
async fn removing_a_rule_restarts_an_idle_worker() {
    let env = common::env().await;
    let (topic, thread) = warm_topic(&env).await;
    allowed_always(&env, thread, "make").await;
    let (_, v) = env.call("GET", &format!("/api/topics/{topic}/permissions"), None).await;
    let rule_id = v["rules"][0]["id"].as_i64().unwrap();
    let (s, _) = env.call("DELETE", &format!("/api/topics/{topic}/permissions/{}", rule_id + 99), None).await;
    assert_eq!(s, 404);
    let (s, v) = env.call("DELETE", &format!("/api/topics/{topic}/permissions/{rule_id}"), None).await;
    assert_eq!((s.as_u16(), v["removed"].as_bool(), v["applies"].as_str()), (200, Some(true), Some("now")));
    wait_worker(&env, "nier-2").await;
    let spec = env.engine.spec("nier-2").unwrap();
    assert!(spec.allow_rules.is_empty());
    assert_eq!(spec.resume.unwrap().session, "session-nier-1");
    let (_, v) = env.call("GET", &format!("/api/topics/{topic}/permissions"), None).await;
    assert!(v["rules"].as_array().unwrap().is_empty());
    let (s, _) = env.call("GET", "/api/topics/9999/permissions", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn an_external_judge_starts_new_topics_in_default_and_an_auto_topic_in_default_with_one_notice() {
    let env = common::env_with(|c| c.permission_judge = nier::config::PermissionJudge::External).await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["perm_mode"], "default");
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    assert_eq!(env.engine.spec("nier-1").unwrap().perm_mode, "default");
    let notices = |events: Vec<serde_json::Value>| events.iter().filter(|e| e["kind"] == "notice" && e["body"]["text"] == nier::services::topic_ops::AUTO_OFF_NOTICE).count();
    assert_eq!(notices(env.events(thread).await), 0);
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "auto"}))).await;
    assert_eq!((s.as_u16(), v["mode"].as_str()), (200, Some("auto")));
    wait_worker(&env, "nier-2").await;
    assert_eq!(env.engine.spec("nier-2").unwrap().perm_mode, "default");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["perm_mode"], "auto");
    assert_eq!(notices(env.events(thread).await), 1);
    env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "plan"}))).await;
    wait_worker(&env, "nier-3").await;
    assert_eq!(env.engine.spec("nier-3").unwrap().perm_mode, "plan");
    env.call("POST", &format!("/api/threads/{thread}/mode"), Some(json!({"mode": "auto"}))).await;
    wait_worker(&env, "nier-4").await;
    assert_eq!(env.engine.spec("nier-4").unwrap().perm_mode, "default");
    assert_eq!(notices(env.events(thread).await), 1);
}

#[tokio::test]
async fn with_the_external_judge_a_pi_thread_leaves_the_topic_mode_alone_and_gets_the_unchecked_notice() {
    let env = common::env_with(|c| c.permission_judge = nier::config::PermissionJudge::External).await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s.as_u16(), v["engine"].as_str(), v["auto"].as_bool()), (200, Some("pi"), Some(true)), "{v}");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["perm_mode"], "default");
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    assert_eq!(env.engine.spec("nier-pi-1").unwrap().perm_mode, "auto");
    assert_eq!(notices(env.events(thread).await, &nier::services::topic_ops::unchecked_notice("pi")), 1);
    assert_eq!(notices(env.events(thread).await, nier::services::topic_ops::AUTO_OFF_NOTICE), 0);
}

#[tokio::test]
async fn the_nier_judge_keeps_new_topics_in_auto_with_no_notice() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    assert_eq!(env.engine.spec("nier-1").unwrap().perm_mode, "auto");
    assert!(env.events(thread).await.iter().all(|e| e["kind"] != "notice"));
}

async fn set_thread_engine(env: &common::Env, thread: i64, engine: &str) {
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": engine}))).await;
    assert_eq!(s, 200, "{v}");
}

async fn restart_across_engines(from: &str, to: &str, first: &str, second: &str) {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    set_thread_engine(&env, thread, from).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    wait_worker(&env, first).await;
    env.idle(thread).await;
    set_thread_engine(&env, thread, to).await;
    nier::services::workers::restart_resume(&env.state, thread).await.unwrap();
    assert!(env.engine.sent(first).iter().any(|t| t.contains("handoff")));
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "again"}))).await;
    wait_worker(&env, second).await;
    let spec = env.engine.spec(second).unwrap();
    assert!(spec.resume.is_none());
    assert!(spec.bootstrap.unwrap().contains("handoff: fake conversation state"));
}

#[tokio::test]
async fn restart_resume_across_engines_swaps_with_a_summary() {
    restart_across_engines("claude-code", "pi", "nier-1", "nier-pi-2").await;
}

#[tokio::test]
async fn restart_resume_from_pi_to_claude_code_swaps_with_a_summary() {
    restart_across_engines("pi", "claude-code", "nier-pi-1", "nier-2").await;
}

#[tokio::test]
async fn resume_full_refuses_a_session_of_another_engine() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    set_thread_engine(&env, thread, "pi").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    assert_eq!(nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    let events = env.events(thread).await;
    let marker = events.iter().find(|e| e["body"]["kind"] == "swap").unwrap();
    assert_eq!(marker["body"]["engine"], "pi");
    set_thread_engine(&env, thread, "claude-code").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/resume-full"), None).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("ran on pi"), "{v}");
}

fn engine_markers(events: &[serde_json::Value]) -> Vec<serde_json::Value> {
    events.iter().filter(|e| e["body"]["kind"] == "engine").map(|e| e["body"].clone()).collect()
}

async fn new_job(env: &common::Env) -> i64 {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    t["threads"][0]["id"].as_i64().unwrap()
}

#[tokio::test]
async fn switching_engine_with_a_live_idle_worker_swaps_now() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("now")), "{v}");
    assert!(env.engine.sent("nier-1").iter().any(|t| t.contains("handoff")));
    assert!(!env.engine.live_names().await.contains(&"nier-1".to_string()));
    let markers = engine_markers(&env.events(thread).await);
    assert_eq!(markers.len(), 1);
    assert_eq!((markers[0]["from"].as_str(), markers[0]["to"].as_str()), (Some("claude-code"), Some("pi")));
    assert_eq!(markers[0]["text"], "Engine changed: Claude Code \u{2192} pi, resumed from a summary");
    assert_eq!(markers[0]["session_id"], "session-nier-1");
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "again"}))).await;
    wait_worker(&env, "nier-pi-2").await;
    let spec = env.engine.spec("nier-pi-2").unwrap();
    assert!(spec.resume.is_none());
    assert!(spec.bootstrap.unwrap().contains("handoff: fake conversation state"));
}

#[tokio::test]
async fn a_message_sent_during_an_engine_swap_goes_to_the_new_engine_once() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    env.idle(thread).await;
    env.engine.set_handoff_delay_ms(300);
    let swap_path = format!("/api/threads/{thread}/engine");
    let swap = env.call("POST", &swap_path, Some(json!({"engine": "pi"})));
    let message = async {
        common::wait_for("the worker is stopping", async || env.state.workers.get(thread).is_some_and(|r| r.status_for_tests().stopping)).await;
        env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "second"}))).await;
    };
    let ((s, v), ()) = tokio::join!(swap, message);
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("now")), "{v}");
    wait_worker(&env, "nier-pi-2").await;
    let sent = env.wait_sent("nier-pi-2", 2).await;
    assert_eq!(sent.iter().filter(|t| !t.contains("[nier-internal]") && t.contains("second")).count(), 1);
    assert!(!env.engine.sent("nier-1").iter().any(|t| t.contains("second")));
    assert!(!env.engine.spec("nier-pi-2").unwrap().bootstrap.unwrap().contains("[user] second"));
    assert!(!env.engine.names().iter().any(|n| n == "nier-2"));
}

#[tokio::test]
async fn an_engine_switch_whose_agent_writes_no_summary_still_switches() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    env.idle(thread).await;
    env.engine.set_no_handoff(true);
    env.engine.set_handoff_delay_ms(300);
    let swap_path = format!("/api/threads/{thread}/engine");
    let swap = env.call("POST", &swap_path, Some(json!({"engine": "pi"})));
    let message = async {
        common::wait_for("the worker is stopping", async || env.state.workers.get(thread).is_some_and(|r| r.status_for_tests().stopping)).await;
        env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "second"}))).await;
    };
    let ((s, v), ()) = tokio::join!(swap, message);
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("now")), "{v}");
    let row = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap();
    assert_eq!(row.engine, "pi");
    wait_worker(&env, "nier-pi-2").await;
    let sent = env.wait_sent("nier-pi-2", 2).await;
    assert_eq!(sent.iter().filter(|t| !t.contains("[nier-internal]") && t.contains("second")).count(), 1);
    assert!(!env.engine.sent("nier-1").iter().any(|t| t.contains("second")));
    let bootstrap = env.engine.spec("nier-pi-2").unwrap().bootstrap.unwrap();
    assert!(bootstrap.contains("## Where the conversation stands\nnothing recorded"), "{bootstrap}");
    assert!(bootstrap.contains("[user] hi"), "{bootstrap}");
    assert!(!bootstrap.contains("[user] second"), "{bootstrap}");
    let markers = engine_markers(&env.events(thread).await);
    assert_eq!(markers[0]["text"], "Engine changed: Claude Code \u{2192} pi, resumed from the record (the previous agent wrote no summary)");
}

#[tokio::test]
async fn a_message_waiting_on_the_start_lock_starts_the_engine_set_meanwhile() {
    let env = common::env().await;
    let (_, a) = warm_topic(&env).await;
    env.idle(a).await;
    let b = env.new_thread("other").await;
    env.engine.set_start_delay(std::time::Duration::from_millis(800));
    env.call("POST", &format!("/api/threads/{b}/messages"), Some(json!({"text": "slow start"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    env.call("POST", &format!("/api/threads/{a}/messages"), Some(json!({"text": "second"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let running = env.state.workers.get(a).unwrap();
    nier::services::workers::swap_to(&env.state, &running, Some("pi")).await.unwrap();
    wait_worker(&env, "nier-pi-3").await;
    assert!(!env.engine.names().iter().any(|n| n == "nier-3"), "{:?}", env.engine.names());
    assert!(!env.engine.sent("nier-1").iter().any(|t| t.contains("second")));
}

#[tokio::test]
async fn switching_while_the_agent_works_is_409() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    env.idle(thread).await;
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "t".into(), name: "Bash".into(), input: json!({}) });
    env.wait_events(thread, 3).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("the agent is working; change the engine when it is idle")), "{v}");
    let row = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap();
    assert_eq!(row.engine, "claude-code");
    assert!(engine_markers(&env.events(thread).await).is_empty());
}

#[tokio::test]
async fn a_late_swap_refusal_gives_its_reason() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    env.idle(thread).await;
    let running = env.state.workers.get(thread).unwrap();
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "t".into(), name: "Bash".into(), input: json!({}) });
    env.wait_events(thread, 3).await;
    let e = nier::services::workers::swap_to(&env.state, &running, Some("pi")).await.unwrap_err();
    assert_eq!(e.to_string(), "the agent is working; try again when it is idle");
    assert!(!running.status_for_tests().stopping);
}

#[tokio::test]
async fn a_database_error_during_a_swap_is_an_error_not_a_question() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    env.idle(thread).await;
    let running = env.state.workers.get(thread).unwrap();
    sqlx::query("ALTER TABLE pending RENAME TO pending_gone").execute(&env.state.pool).await.unwrap();
    let e = nier::services::workers::swap_to(&env.state, &running, Some("pi")).await.unwrap_err();
    assert!(matches!(e, nier::services::workers::SwapError::Failed(nier::error::ServiceError::Db(_))), "{e}");
    assert!(!running.status_for_tests().stopping);
    assert!(env.engine.live_names().await.contains(&"nier-1".to_string()));
}

#[tokio::test]
async fn a_move_whose_agent_writes_no_summary_still_stops_its_worker() {
    let env = common::env().await;
    let (topic, thread) = warm_topic(&env).await;
    env.idle(thread).await;
    nier::db::topics::insert_thread(&env.state.pool, topic, None, "second", 0, "claude-code", 1).await.unwrap();
    let (_, b) = env.call("POST", "/api/topics", Some(json!({"name": "b", "kind": "task"}))).await;
    env.engine.set_no_handoff(true);
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/move"), Some(json!({"topic_id": b["id"], "dry_run": false}))).await;
    assert_eq!(s.as_u16(), 200, "{v}");
    assert!(env.state.workers.get(thread).is_none());
}

#[tokio::test]
async fn a_restart_whose_agent_writes_no_summary_still_applies_now() {
    let dir = tempfile::tempdir().unwrap();
    let command = fake_models(dir.path(), PI_LIST);
    let env = common::env_with(|c| c.models_command = command).await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    set_thread_engine(&env, thread, "pi").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.idle(thread).await;
    env.engine.set_no_handoff(true);
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/model"), Some(json!({"model": "ccflare-codex/astra", "effort": "low"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("now")), "{v}");
    assert!(env.state.workers.get(thread).is_none());
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "again"}))).await;
    wait_worker(&env, "nier-pi-2").await;
    assert_eq!(env.engine.spec("nier-pi-2").unwrap().model, "ccflare-codex/astra");
}

#[tokio::test]
async fn switching_a_cold_thread_needs_no_summary() {
    let env = common::env().await;
    let thread = new_job(&env).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("next_start")), "{v}");
    let markers = engine_markers(&env.events(thread).await);
    assert_eq!(markers.len(), 1);
    assert!(markers[0]["session_id"].is_null());
}

#[tokio::test]
async fn claude_to_pi_and_back_leaves_two_markers_and_the_old_exchange() {
    let env = common::env().await;
    let (_, thread) = warm_topic(&env).await;
    set_thread_engine(&env, thread, "pi").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "second"}))).await;
    wait_worker(&env, "nier-pi-2").await;
    env.wait_events(thread, 6).await;
    set_thread_engine(&env, thread, "claude-code").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "third"}))).await;
    wait_worker(&env, "nier-3").await;
    let events = env.events(thread).await;
    assert_eq!(engine_markers(&events).len(), 2);
    assert!(events.iter().any(|e| e["body"].to_string().contains("echo: hi")));
}

#[tokio::test]
async fn changing_the_topic_default_leaves_existing_threads_and_feeds_the_next_one() {
    let env = common::env().await;
    let (_, area) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "area"}))).await;
    let id = area["id"].as_i64().unwrap();
    let mut rx = env.state.bus.subscribe();
    let (s, v) = env.call("POST", &format!("/api/topics/{id}/engine"), Some(json!({"engine": "agy"}))).await;
    assert_eq!((s.as_u16(), v["default_engine"].as_str()), (200, Some("agy")), "{v}");
    let mut topics_sent = 0;
    while let Ok(m) = rx.try_recv() {
        if matches!(m, nier::services::stream::StreamMsg::Topics) {
            topics_sent += 1;
        }
    }
    assert_eq!(topics_sent, 1);
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "next", "kind": "task", "parent_topic": id}))).await;
    assert_eq!(t["default_engine"], "agy");
    assert_eq!((t["threads"][0]["engine"].as_str(), t["threads"][1]["engine"].as_str()), (Some("claude-code"), Some("agy")));
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let agy = list.as_array().unwrap().iter().flat_map(|t| t["threads"].as_array().unwrap()).find(|th| th["engine"] == "agy").unwrap();
    assert_eq!(agy["effort_effective"], "medium");
}

#[tokio::test]
async fn the_topic_default_route_checks_topic_engine_and_kind() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let (s, _) = env.call("POST", &format!("/api/topics/{id}/engine"), Some(json!({"engine": "gemini"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", "/api/topics/999/engine", Some(json!({"engine": "pi"}))).await;
    assert_eq!(s, 404);
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let chat = nier::db::topics::chat_topic(&env.state.pool).await.unwrap().unwrap();
    let (s, _) = env.call("POST", &format!("/api/topics/{}/engine", chat.id), Some(json!({"engine": "pi"}))).await;
    assert_eq!(s, 409);
}
