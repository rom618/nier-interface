mod common;
use nier::db::workers as workers_q;
use nier::services::buttons;
use serde_json::{Value, json};

async fn chat(env: &common::Env) -> (i64, i64) {
    let (s, v) = env.call("GET", "/api/chat", None).await;
    assert_eq!(s, 200, "{v}");
    (v["topic_id"].as_i64().unwrap(), v["thread_id"].as_i64().unwrap())
}

async fn warm(env: &common::Env, thread: i64) {
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
}

async fn press(env: &common::Env, thread: i64, data: Value) -> Result<Value, nier::error::ServiceError> {
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    buttons::press(&env.state, &worker, "propose-route", "This goes to the right place", Some(data)).await
}

async fn items(env: &common::Env) -> Vec<Value> {
    env.call("GET", "/api/items?all=true", None).await.1.as_array().unwrap().clone()
}

#[tokio::test]
async fn chat_topic_is_made_once_and_never_gets_a_slot() {
    let env = common::env().await;
    let (a, thread) = chat(&env).await;
    let (b, _) = chat(&env).await;
    assert_eq!(a, b);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let chats: Vec<&Value> = list.as_array().unwrap().iter().filter(|t| t["kind"] == "chat").collect();
    assert_eq!(chats.len(), 1);
    warm(&env, thread).await;
    let (_, slots) = env.call("GET", "/api/slots", None).await;
    assert!(!slots.to_string().contains(&format!("{a}")) || slots["slots"].as_array().unwrap().iter().all(|s| s != &json!(a)), "{slots}");
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "second chat", "kind": "chat"}))).await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn chat_worker_knows_the_active_topics_and_the_routing_rule() {
    let env = common::env().await;
    env.new_thread("camille").await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let boot = env.engine.spec(&env.engine.names()[0]).unwrap().bootstrap.unwrap();
    assert!(boot.contains("propose-route") && boot.contains("camille"), "{boot}");
    assert!(!boot.contains("#1 Chat"));
}

#[tokio::test]
async fn propose_route_from_another_topic_is_refused() {
    let env = common::env().await;
    let t = env.new_thread("work").await;
    warm(&env, t).await;
    let err = press(&env, t, json!({"new_topic": "x", "text": "hello"})).await.unwrap_err();
    assert!(err.to_string().contains("propose-route is for the Chat conversation"), "{err}");
    assert!(items(&env).await.is_empty());
}

#[tokio::test]
async fn propose_route_needs_exactly_one_target_and_a_message() {
    let env = common::env().await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    assert!(press(&env, thread, json!({"text": "hello"})).await.is_err());
    assert!(press(&env, thread, json!({"text": "hello", "topic_id": 1, "new_topic": "y"})).await.is_err());
    assert!(press(&env, thread, json!({"topic_id": 1})).await.is_err());
    assert!(press(&env, thread, json!({"text": "hello", "topic_id": 999})).await.is_err());
}

#[tokio::test]
async fn send_creates_a_new_topic_and_delivers_the_text() {
    let env = common::env().await;
    let (chat_topic, thread) = chat(&env).await;
    warm(&env, thread).await;
    let out = press(&env, thread, json!({"new_topic": "e2e-route", "text": "import the new volumes"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!((card["kind"].as_str(), card["blocking"].as_bool(), card["topic_id"].as_i64()), (Some("route"), Some(false), Some(chat_topic)));
    assert_eq!(card["body"], "import the new volumes");
    assert_eq!(card["choices"][0]["label"], "Create e2e-route and send");
    assert_eq!(card["choices"][1], json!({"id": "dismiss", "label": "Not now"}));
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert!(topics.as_array().unwrap().iter().all(|t| t["name"] != "e2e-route"), "nothing exists before the click");
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "send"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["state"].as_str(), v["result"]["created"].as_bool(), v["result"]["name"].as_str()), (Some("closed"), Some(true), Some("e2e-route")));
    assert_eq!(v["closed"]["line"], "sent to e2e-route");
    let new_thread = v["result"]["thread_id"].as_i64().unwrap();
    env.wait_events(new_thread, 2).await;
    let events = env.events(new_thread).await;
    assert_eq!(events.iter().find(|e| e["kind"] == "user_text").unwrap()["body"]["text"], "import the new volumes");
}

#[tokio::test]
async fn nothing_reaches_an_existing_topic_before_the_click() {
    let env = common::env().await;
    let target = env.new_thread("camille").await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let camille = topics.as_array().unwrap().iter().find(|t| t["name"] == "camille").unwrap()["id"].as_i64().unwrap();
    let out = press(&env, thread, json!({"topic_id": camille, "text": "add the volume"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(env.events(target).await.is_empty());
    assert_eq!(env.engine.names().len(), 1);
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!(card["choices"][0]["label"], "Send to camille");
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "send"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["result"]["created"], false);
    env.wait_events(target, 2).await;
    assert_eq!(env.events(target).await.iter().find(|e| e["kind"] == "user_text").unwrap()["body"]["text"], "add the volume");
}

#[tokio::test]
async fn dismiss_sends_nothing() {
    let env = common::env().await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let out = press(&env, thread, json!({"new_topic": "never-made", "text": "x"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "dismiss"}))).await;
    assert_eq!((s.as_u16(), v["state"].as_str(), v["closed"]["line"].as_str()), (200, Some("closed"), Some("not sent")));
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert!(topics.as_array().unwrap().iter().all(|t| t["name"] != "never-made"));
    assert_eq!(env.engine.names().len(), 1);
    let (s, _) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "send"}))).await;
    assert_eq!(s, 409);
}
