mod common;
use serde_json::json;

#[tokio::test]
async fn subagents_are_listed_and_browsable_read_only() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let folder = env.state.config.issues_dir.join("job");
    let proj = nier::engine::claude_code::transcript::project_dir(&env.state.config.claude_projects_dir, &folder);
    let sub = proj.join("session-nier-1/subagents");
    std::fs::create_dir_all(&sub).unwrap();
    let lines = [
        json!({"type": "user", "uuid": "u1", "timestamp": "2026-11-30T10:00:00.000Z", "message": {"content": "scan the repo"}}),
        json!({"type": "assistant", "uuid": "a1", "timestamp": "2026-11-30T10:00:04.000Z", "message": {"id": "m1", "model": "haiku", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}], "usage": {"input_tokens": 1, "output_tokens": 2}}}),
    ];
    std::fs::write(sub.join("agent-zz9.jsonl"), lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    std::fs::write(sub.join("agent-zz9.meta.json"), json!({"agentType": "Explore", "description": "Scan", "finished": false}).to_string()).unwrap();
    let (s, list) = env.call("GET", &format!("/api/threads/{t}/subagents"), None).await;
    assert_eq!(s, 200);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], format!("{t}-zz9"));
    assert_eq!(list[0]["type"], "Explore");
    assert_eq!(list[0]["state"], "running");
    assert_eq!(list[0]["tokens"], 3);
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
