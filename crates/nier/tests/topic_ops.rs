mod common;
use nier::engine::EngineEventKind;
use serde_json::json;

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
    for _ in 0..100 {
        if env.state.workers.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(env.state.workers.is_empty());
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["perm_mode"], "accept edits");
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "again"}))).await;
    env.settle(thread).await;
    assert_eq!(env.engine.spec("nier-2").unwrap().perm_mode, "acceptEdits");
    let (s, _) = env.call("POST", "/api/threads/999/mode", Some(json!({"mode": "plan"}))).await;
    assert_eq!(s, 404);
    let _ = topic;
}

#[tokio::test]
async fn engine_route_knows_claude_code_and_pi_only() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/topics/{id}/engine"), Some(json!({"engine": "claude-code"}))).await;
    assert_eq!((s.as_u16(), v["engine"].as_str()), (200, Some("claude-code")));
    let (s, _) = env.call("POST", &format!("/api/topics/{id}/engine"), Some(json!({"engine": "codex"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", "/api/topics/999/engine", Some(json!({"engine": "claude-code"}))).await;
    assert_eq!(s, 404);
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
async fn a_pi_topic_starts_a_pi_named_worker_and_pi_is_a_known_engine() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let (id, thread) = (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap());
    let (s, v) = env.call("POST", &format!("/api/topics/{id}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s.as_u16(), v["engine"].as_str()), (200, Some("pi")));
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    assert_eq!(env.engine.names(), vec!["nier-pi-1".to_string()]);
}
