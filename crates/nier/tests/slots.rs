mod common;
use serde_json::json;

async fn topic(env: &common::Env, name: &str) -> (i64, i64) {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

#[tokio::test]
async fn twenty_empty_slots_first_free_on_worker_start_and_sticky() {
    let env = common::env().await;
    let (_, v) = env.call("GET", "/api/slots", None).await;
    assert_eq!(v["slots"].as_array().unwrap().len(), 20);
    assert!(v["slots"].as_array().unwrap().iter().all(|s| s.is_null()));
    let (a, ta) = topic(&env, "a").await;
    let (b, tb) = topic(&env, "b").await;
    env.call("POST", &format!("/api/threads/{tb}/messages"), Some(json!({"text": "hi"}))).await;
    env.settle(tb).await;
    env.call("POST", &format!("/api/threads/{ta}/messages"), Some(json!({"text": "hi"}))).await;
    env.settle(ta).await;
    env.call("POST", &format!("/api/threads/{ta}/messages"), Some(json!({"text": "again"}))).await;
    env.settle(ta).await;
    let (_, v) = env.call("GET", "/api/slots", None).await;
    assert_eq!(v["slots"][0], b);
    assert_eq!(v["slots"][1], a);
    assert!(v["slots"][2].is_null());
}

#[tokio::test]
async fn first_block_takes_a_slot_without_a_worker() {
    let env = common::env().await;
    let (a, ta) = topic(&env, "a").await;
    nier::services::pending::open(&env.state, ta, None, "question", &json!({"text": "q?"})).await.unwrap();
    let (_, v) = env.call("GET", "/api/slots", None).await;
    assert_eq!(v["slots"][0], a);
}

#[tokio::test]
async fn move_pin_and_validation() {
    let env = common::env().await;
    let (a, ta) = topic(&env, "a").await;
    let (b, tb) = topic(&env, "b").await;
    for t in [ta, tb] {
        env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    }
    let mut slots = vec![serde_json::Value::Null; 20];
    slots[4] = json!(a);
    slots[0] = json!(b);
    let (s, v) = env.call("PUT", "/api/slots", Some(json!({"slots": slots}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["slots"][4], a);
    let (s, v) = env.call("POST", "/api/slots/5/pin", Some(json!({"pinned": true}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["pinned"][4], true);
    let mut moved = vec![serde_json::Value::Null; 20];
    moved[7] = json!(a);
    let (s, _) = env.call("PUT", "/api/slots", Some(json!({"slots": moved}))).await;
    assert_eq!(s, 409);
    let mut dup = vec![serde_json::Value::Null; 20];
    dup[0] = json!(a);
    dup[1] = json!(a);
    let (s, _) = env.call("PUT", "/api/slots", Some(json!({"slots": dup}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("PUT", "/api/slots", Some(json!({"slots": [null]}))).await;
    assert_eq!(s, 400);
    let mut ghost = vec![serde_json::Value::Null; 20];
    ghost[0] = json!(9999);
    ghost[4] = json!(a);
    let (s, _) = env.call("PUT", "/api/slots", Some(json!({"slots": ghost}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", "/api/slots/3/pin", Some(json!({"pinned": true}))).await;
    assert_eq!(s, 409);
    let (s, _) = env.call("POST", "/api/slots/99/pin", Some(json!({"pinned": true}))).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn archiving_frees_an_unpinned_slot() {
    let env = common::env().await;
    let (a, ta) = topic(&env, "a").await;
    env.call("POST", &format!("/api/threads/{ta}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(ta, 2).await;
    let (s, v) = env.call("POST", &format!("/api/topics/{a}/archive"), None).await;
    assert_eq!(s, 200, "{v}");
    let (_, v) = env.call("GET", "/api/slots", None).await;
    assert!(v["slots"][0].is_null());
}
