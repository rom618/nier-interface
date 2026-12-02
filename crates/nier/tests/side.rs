mod common;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

fn fake_claude(dir: &std::path::Path, body: &str) -> String {
    let path = dir.join("claude-fake");
    std::fs::write(&path, format!("#!/bin/bash\nprintf '%s\\n' \"$@\" > {}/args.txt\npwd > {}/cwd.txt\n{body}\n", dir.display(), dir.display())).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

async fn warm(env: &common::Env, name: &str) -> i64 {
    let t = env.new_thread(name).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "my cat is Miso"}))).await;
    env.wait_events(t, 2).await;
    t
}

#[tokio::test]
async fn btw_forks_without_persistence_and_without_tools() {
    let bin_dir = tempfile::tempdir().unwrap();
    let bin = fake_claude(bin_dir.path(), "echo 'Miso.'");
    let env = common::env_with(|c| c.claude_bin = bin).await;
    let t = warm(&env, "job").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/btw"), Some(json!({"question": "-what is my cat's name?"}))).await;
    assert_eq!((s.as_u16(), v["answer"].as_str()), (200, Some("Miso.")), "{v}");
    let args = std::fs::read_to_string(bin_dir.path().join("args.txt")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(&args[..3], ["-p", "--resume", "session-nier-1"]);
    for flag in ["--fork-session", "--no-session-persistence", "--strict-mcp-config", "--disable-slash-commands"] {
        assert!(args.contains(&flag), "{flag} missing in {args:?}");
    }
    let at = |flag: &str| args.iter().position(|a| *a == flag).unwrap();
    assert_eq!(args[at("--tools") + 1], "", "no tools");
    assert_eq!(args[at("--model") + 1], "opus");
    assert_eq!(args[args.len() - 2..], ["--", "-what is my cat's name?"]);
    let cwd = std::fs::read_to_string(bin_dir.path().join("cwd.txt")).unwrap();
    assert_eq!(std::path::Path::new(cwd.trim()).canonicalize().unwrap(), env.topic_folder("job").await.canonicalize().unwrap());
}

#[tokio::test]
async fn btw_answer_is_not_in_the_conversation() {
    let bin_dir = tempfile::tempdir().unwrap();
    let bin = fake_claude(bin_dir.path(), "echo 'Miso.'");
    let env = common::env_with(|c| c.claude_bin = bin).await;
    let t = warm(&env, "job").await;
    let before = env.events(t).await;
    let sent_before = env.engine.sent("nier-1");
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/btw"), Some(json!({"question": "name?"}))).await;
    assert_eq!(s, 200);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(env.events(t).await, before);
    assert_eq!(env.engine.sent("nier-1"), sent_before);
}

#[tokio::test]
async fn btw_errors_are_409_without_a_session_and_for_pi_504_on_timeout() {
    let bin_dir = tempfile::tempdir().unwrap();
    let bin = fake_claude(bin_dir.path(), "sleep 5");
    let mut env = common::env_with(|c| c.claude_bin = bin).await;
    let cold = env.new_thread("cold").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{cold}/btw"), Some(json!({"question": "x"}))).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("no session yet")));
    let (s, _) = env.call("POST", "/api/threads/999/btw", Some(json!({"question": "x"}))).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("POST", &format!("/api/threads/{cold}/btw"), Some(json!({"question": "  "}))).await;
    assert_eq!(s, 400);
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "pied", "kind": "task"}))).await;
    let (topic, pi) = (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap());
    env.call("POST", &format!("/api/topics/{topic}/engine"), Some(json!({"engine": "pi"}))).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{pi}/btw"), Some(json!({"question": "x"}))).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("pi has no side questions")));
    let t = warm(&env, "job").await;
    env.state.side = std::sync::Arc::new(nier::services::side::ClaudeSideRunner { timeout: std::time::Duration::from_millis(200) });
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/btw"), Some(json!({"question": "slow"}))).await;
    assert_eq!(s, 504, "{v}");
    assert!(v["error"].as_str().unwrap().contains("120 seconds"));
}

#[tokio::test]
async fn btw_is_a_native_client_command_not_a_blocked_one() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (_, list) = env.call("GET", &format!("/api/threads/{t}/commands"), None).await;
    let btw = list.as_array().unwrap().iter().find(|c| c["name"] == "btw").unwrap().clone();
    assert_eq!(btw["client"], true);
}
