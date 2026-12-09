mod common;
use nier::engine::claude_code::transcript::Parser;
use nier::engine::{EngineEventKind, fake::FakeEngine};
use serde_json::json;

fn fixture_kinds() -> Vec<EngineEventKind> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tasks.jsonl");
    let mut parser = Parser::new();
    std::fs::read_to_string(path).unwrap().lines().flat_map(|l| parser.parse_line(l)).map(|e| e.kind).filter(|k| !matches!(k, EngineEventKind::UserText { .. })).collect()
}

fn feed(engine: &FakeEngine, name: &str, kinds: Vec<EngineEventKind>) {
    for k in kinds {
        engine.push(name, k);
    }
}

async fn tasks(env: &common::Env, t: i64) -> Vec<(String, String)> {
    let (s, v) = env.call("GET", &format!("/api/threads/{t}/tasks"), None).await;
    assert_eq!(s, 200);
    v.as_array().unwrap().iter().map(|x| (x["text"].as_str().unwrap().to_string(), x["state"].as_str().unwrap().to_string())).collect()
}

async fn wait_tasks(env: &common::Env, t: i64, n: usize) -> Vec<(String, String)> {
    for _ in 0..200 {
        let list = tasks(env, t).await;
        if list.len() >= n {
            return list;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("never got {n} tasks");
}

#[tokio::test]
async fn real_transcript_fixture_gives_the_checklist() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let before = env.events(t).await.len();
    let kinds = fixture_kinds();
    let calls = kinds.iter().filter(|k| matches!(k, EngineEventKind::ToolCall { .. } | EngineEventKind::ToolResult { .. })).count();
    feed(&env.engine, "nier-1", kinds);
    env.wait_events(t, before + calls).await;
    let list = wait_tasks(&env, t, 3).await;
    assert_eq!(list.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), ["done", "todo", "todo"]);
    assert_eq!(list[0].0, "Step 1: Confirm task tools are loaded");
}

#[tokio::test]
async fn tasks_route_lists_the_current_worker_tasks_only() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    feed(&env.engine, "nier-1", fixture_kinds());
    wait_tasks(&env, t, 3).await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    env.engine.die("nier-1");
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "again"}))).await;
    env.wait_sent("nier-2", 2).await;
    assert_eq!(tasks(&env, t).await, vec![]);
}

#[tokio::test]
async fn unknown_thread_is_404() {
    let env = common::env().await;
    let (s, _) = env.call("GET", "/api/threads/999/tasks", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_finished_task_tool_call_is_published_on_the_stream() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let mut rx = env.state.bus.subscribe();
    feed(&env.engine, "nier-1", fixture_kinds());
    let mut last = None;
    for _ in 0..200 {
        match tokio::time::timeout(std::time::Duration::from_millis(50), rx.recv()).await {
            Ok(Ok(nier::services::stream::StreamMsg::Tasks { thread_id, tasks })) if thread_id == t => last = Some(tasks),
            Ok(_) => {}
            Err(_) => {
                if last.as_ref().is_some_and(|l| l.len() == 3) {
                    break;
                }
            }
        }
    }
    assert_eq!(last.unwrap().len(), 3);
}

#[tokio::test]
async fn a_resumed_worker_keeps_the_tasks_of_its_session() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    feed(&env.engine, "nier-1", fixture_kinds());
    wait_tasks(&env, t, 3).await;
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.settle(t).await;
    let mut answer = (axum::http::StatusCode::CONFLICT, json!(null));
    for _ in 0..200 {
        answer = env.call("POST", &format!("/api/threads/{t}/mode"), Some(json!({"mode": "plan"}))).await;
        if answer.0 == 200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(answer.0, 200, "the worker never went idle: {}", answer.1);
    for _ in 0..200 {
        if env.engine.spec("nier-2").is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(env.engine.spec("nier-2").unwrap().resume.is_some());
    let mut sessions = Vec::new();
    for _ in 0..200 {
        sessions = nier::db::workers::sessions_for_thread(&env.state.pool, t).await.unwrap();
        if sessions.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(sessions.len() == 2 && sessions[0] == sessions[1], "the restart resumed the same session: {sessions:?}");
    assert_eq!(tasks(&env, t).await.len(), 3);
}
