mod common;
use nier::engine::EngineEventKind;
use nier::services::ports::WorkerControl;
use serde_json::{Value, json};

async fn send(env: &common::Env, thread: i64, text: &str) -> i64 {
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": text}))).await;
    assert_eq!(s, 200, "{v}");
    v["event_id"].as_i64().unwrap()
}

async fn body_of(env: &common::Env, thread: i64, id: i64) -> Value {
    env.events(thread).await.into_iter().find(|e| e["id"] == id).unwrap()["body"].clone()
}

async fn warm_thread(env: &common::Env) -> (i64, String) {
    let thread = env.new_thread("job").await;
    send(env, thread, "hi").await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let name = env.engine.names()[0].clone();
    env.engine.set_no_echo(true);
    (thread, name)
}

#[tokio::test]
async fn a_skill_command_is_read_when_claude_code_records_its_command_line() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    let id = send(&env, thread, "/dataviz hi").await;
    env.wait_delivery(thread, id, "delivered").await;
    assert!(body_of(&env, thread, id).await.get("read_at").is_none());
    env.engine.push(&name, EngineEventKind::HarnessText { text: "<command-message>dataviz</command-message>\n<command-name>/dataviz</command-name>\n<command-args>hi</command-args>".into() });
    common::wait_for("the skill command read", async || body_of(&env, thread, id).await["read_by"] == "echo").await;
    let shown = env.events(thread).await.iter().filter(|e| e["kind"] == "user_text" && e["body"]["text"] == "/dataviz hi").count();
    assert_eq!(shown, 1);
}

#[tokio::test]
async fn a_message_sent_while_a_form_was_open_is_read_at_the_first_agent_text_after_it() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    nier::db::pending::insert(&env.state.pool, thread, None, "permission", "{}", nier::db::now_ms()).await.unwrap();
    let id = env.state.send_from_app(thread, "use green instead").await.unwrap().id;
    let body = env.wait_delivery(thread, id, "delivered").await["body"].clone();
    assert_eq!(body["during_form"], true);
    assert!(body.get("read_at").is_none());
    env.engine.push(&name, EngineEventKind::AssistantText { text: "green it is".into(), message_id: None, stop_reason: None });
    common::wait_for("read by reaction", async || body_of(&env, thread, id).await["read_by"] == "reaction").await;
}

#[tokio::test]
async fn a_tool_call_also_counts_as_a_reaction() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    nier::db::pending::insert(&env.state.pool, thread, None, "permission", "{}", nier::db::now_ms()).await.unwrap();
    let id = env.state.send_from_app(thread, "stop").await.unwrap().id;
    env.wait_delivery(thread, id, "delivered").await;
    env.engine.push(&name, EngineEventKind::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "ls"}) });
    common::wait_for("read by reaction", async || body_of(&env, thread, id).await["read_by"] == "reaction").await;
}

#[tokio::test]
async fn an_ordinary_message_is_not_read_by_an_agent_text() {
    let env = common::env().await;
    let (thread, name) = warm_thread(&env).await;
    let id = send(&env, thread, "plain words").await;
    env.wait_delivery(thread, id, "delivered").await;
    env.engine.push(&name, EngineEventKind::AssistantText { text: "something".into(), message_id: None, stop_reason: None });
    env.wait_events(thread, 4).await;
    assert!(body_of(&env, thread, id).await.get("read_at").is_none());
}

#[tokio::test]
async fn a_skill_command_right_after_the_bootstrap_is_read_and_its_answer_is_shown() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    env.engine.set_no_echo(true);
    let id = send(&env, thread, "/ping hello there").await;
    env.wait_delivery(thread, id, "delivered").await;
    let name = env.engine.names()[0].clone();
    env.engine.push(&name, EngineEventKind::UserText { text: format!("{}\n{} bootstrap", nier::engine::APP_LABEL, nier::engine::INTERNAL_MARKER) });
    env.engine.push(&name, EngineEventKind::AssistantText { text: "ok".into(), message_id: None, stop_reason: None });
    env.engine.push(&name, EngineEventKind::TurnEnd);
    env.engine.push(&name, EngineEventKind::HarnessText { text: "<command-message>ping</command-message>\n<command-name>/ping</command-name>\n<command-args>hello there</command-args>".into() });
    env.engine.push(&name, EngineEventKind::AssistantText { text: "pong-ok".into(), message_id: None, stop_reason: None });
    common::wait_for("the answer shown", async || env.events(thread).await.iter().any(|e| e["body"]["text"] == "pong-ok")).await;
    assert_eq!(body_of(&env, thread, id).await["read_by"], "echo");
}
