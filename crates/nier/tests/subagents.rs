mod common;
use serde_json::json;

#[tokio::test]
async fn subagents_are_listed_and_browsable_read_only() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let folder = env.topic_folder("job").await;
    let proj = nier::engine::claude_code::transcript::project_dir(&env.state.config.claude_projects_dir, &folder);
    let sub = proj.join("session-nier-1/subagents");
    std::fs::create_dir_all(&sub).unwrap();
    let lines = [
        json!({"type": "user", "uuid": "u1", "timestamp": "2026-11-30T10:00:00.000Z", "message": {"content": "scan the repo"}}),
        json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-11-30T10:00:04.000Z", "message": {"id": "m1", "model": "haiku", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}], "usage": {"input_tokens": 1, "output_tokens": 2}}}),
    ];
    std::fs::write(sub.join("agent-zz9.jsonl"), lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    std::fs::write(sub.join("agent-zz9.meta.json"), json!({"agentType": "Explore", "description": "Scan", "finished": false, "parentAgentId": "top", "spawnDepth": 2, "effort": "low"}).to_string()).unwrap();
    let (s, list) = env.call("GET", &format!("/api/threads/{t}/subagents"), None).await;
    assert_eq!(s, 200);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], format!("{t}-zz9"));
    assert_eq!(list[0]["type"], "Explore");
    assert_eq!((list[0]["parent"].as_str(), list[0]["depth"].as_i64(), list[0]["effort"].as_str()), (Some(format!("{t}-top").as_str()), Some(2), Some("low")));
    assert_eq!(list[0]["kind"], "agent");
    assert_eq!(list[0]["state"], "running");
    assert_eq!(list[0]["tokens"], 1);
    assert_eq!(list[0]["output_tokens"], 2);
    assert_eq!(list[0]["input_tokens"], 1);
    assert_eq!(list[0]["cache_read_tokens"], 0);
    assert_eq!(list[0]["cache_write_tokens"], 0);
    assert_eq!(list[0]["now"], "Bash ls");
    let (s, steps) = env.call("GET", &format!("/api/subagents/{t}-zz9/transcript"), None).await;
    assert_eq!(s, 200);
    assert_eq!(steps[0]["tool"], "Bash");
    let (s, _) = env.call("GET", &format!("/api/subagents/{t}-nope/transcript"), None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/subagents/garbage/transcript", None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("GET", "/api/threads/999/subagents", None).await;
    assert_eq!(s, 404);
}

async fn shells(env: &common::Env, t: i64) -> Vec<serde_json::Value> {
    let (s, list) = env.call("GET", &format!("/api/threads/{t}/subagents"), None).await;
    assert_eq!(s, 200);
    list.as_array().unwrap().iter().filter(|a| a["kind"] == "shell").cloned().collect()
}

async fn wait_shells(env: &common::Env, t: i64, n: usize, state: &str) -> Vec<serde_json::Value> {
    for _ in 0..200 {
        let l = shells(env, t).await;
        if l.len() == n && l.iter().all(|a| a["state"] == state) {
            return l;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("shells never became {state}: {:?}", shells(env, t).await);
}

#[tokio::test]
async fn background_shell_is_listed_until_its_notification() {
    use nier::engine::EngineEventKind;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "tu1".into(), name: "Bash".into(), input: json!({"command": "sleep 100", "run_in_background": true}) });
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "tu1".into(), content: "Command running in background with ID: bmm1x. Output is being written to: /tmp/x/bmm1x.output.".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "tu2".into(), name: "Bash".into(), input: json!({"command": "make watch"}) });
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "tu2".into(), content: "Command was manually backgrounded by user with ID: bz9. Output is being written to: /tmp/x/bz9.output".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "tu3".into(), name: "Bash".into(), input: json!({"command": "ls"}) });
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "tu3".into(), content: "a\nb".into(), is_error: false });
    let running = wait_shells(&env, t, 2, "running").await;
    assert_eq!(running.len(), 2, "{running:?}");
    assert_eq!((running[0]["desc"].as_str(), running[0]["id"].as_str(), running[0]["background"].as_bool()), (Some("sleep 100"), Some(format!("{t}-sh-bmm1x").as_str()), Some(true)));
    assert_eq!(running[1]["desc"], "make watch");
    assert!(running[0]["started"].as_i64().unwrap() > 0 && running[0]["ended"].is_null());
    let note = "<task-notification>\n<task-id>bmm1x</task-id>\n<tool-use-id>tu1</tool-use-id>\n<status>completed</status>\n<summary>Background command \"x\" completed (exit code 0)</summary>\n</task-notification>";
    env.engine.push("nier-1", EngineEventKind::HarnessText { text: note.into() });
    for _ in 0..200 {
        if shells(&env, t).await.iter().any(|a| a["state"] == "done") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let after = shells(&env, t).await;
    assert_eq!(after.iter().map(|a| a["state"].as_str().unwrap()).collect::<Vec<_>>(), ["done", "running"]);
    assert!(after[0]["ended"].as_i64().unwrap() >= after[0]["started"].as_i64().unwrap());
}

async fn bg_of(env: &common::Env, t: i64) -> i64 {
    let (s, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(s, 200);
    snap[t.to_string()]["bg"].as_i64().unwrap()
}

fn write_agent(dir: &std::path::Path, finished: bool, background: bool) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("agent-x.jsonl"), json!({"type": "user", "uuid": "u1", "timestamp": "2026-12-21T10:00:00.000Z", "message": {"content": "dig"}}).to_string() + "\n").unwrap();
    let mut meta = json!({"agentType": "Explore", "description": "dig", "requestNonInteractive": background});
    if finished {
        meta["finished"] = json!(true);
    }
    std::fs::write(dir.join("agent-x.meta.json"), meta.to_string()).unwrap();
}

#[tokio::test]
async fn the_workers_snapshot_counts_running_background_agents() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    assert_eq!(bg_of(&env, t).await, 0);
    let folder = env.topic_folder("job").await;
    let sub = nier::engine::claude_code::subagents::subagents_dir(&env.state.config.claude_projects_dir, &folder, "session-nier-1");
    write_agent(&sub, false, true);
    assert_eq!(bg_of(&env, t).await, 1);
    write_agent(&sub, true, true);
    assert_eq!(bg_of(&env, t).await, 0);
}

#[tokio::test]
async fn the_workers_snapshot_counts_running_background_shells() {
    use nier::engine::EngineEventKind;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "tu1".into(), name: "Bash".into(), input: json!({"command": "sleep 100", "run_in_background": true}) });
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "tu1".into(), content: "Command running in background with ID: bmm1x. Output is being written to: /tmp/x/bmm1x.output.".into(), is_error: false });
    wait_shells(&env, t, 1, "running").await;
    assert_eq!(bg_of(&env, t).await, 1);
}

#[tokio::test]
async fn agents_of_a_replaced_session_do_not_count_in_the_snapshot() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let folder = env.topic_folder("job").await;
    let sub = nier::engine::claude_code::subagents::subagents_dir(&env.state.config.claude_projects_dir, &folder, "session-old");
    write_agent(&sub, false, true);
    sqlx::query("INSERT INTO workers (thread_id, engine, session_id, tmux_name, token_hash, state, started, last_activity) VALUES (?, 'claude-code', 'session-old', '', 'h', 'dead', 1, 1)").bind(t).execute(&env.state.pool).await.unwrap();
    assert_eq!(bg_of(&env, t).await, 0);
}

#[tokio::test]
async fn a_running_foreground_agent_does_not_count_in_the_snapshot() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let folder = env.topic_folder("job").await;
    let sub = nier::engine::claude_code::subagents::subagents_dir(&env.state.config.claude_projects_dir, &folder, "session-nier-1");
    write_agent(&sub, false, false);
    assert_eq!(bg_of(&env, t).await, 0);
}

#[tokio::test]
async fn a_worker_whose_thread_row_is_gone_counts_zero_without_failing_the_snapshot() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let other = env.new_thread("other").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    env.call("POST", &format!("/api/threads/{other}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(other, 2).await;
    let mut conn = env.state.pool.acquire().await.unwrap();
    sqlx::query("PRAGMA foreign_keys = OFF").execute(&mut *conn).await.unwrap();
    sqlx::query("DELETE FROM threads WHERE id = ?").bind(t).execute(&mut *conn).await.unwrap();
    sqlx::query("PRAGMA foreign_keys = ON").execute(&mut *conn).await.unwrap();
    drop(conn);
    let (s, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(s, 200, "{snap}");
    assert_eq!(snap[t.to_string()]["bg"], 0);
    assert_eq!(snap[other.to_string()]["bg"], 0);
}
