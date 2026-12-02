mod common;
use nier::engine::EngineEventKind;
use serde_json::json;

async fn say(env: &common::Env, thread: i64, text: &str) {
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": text}))).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn blocked_command_as_message_is_400() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    for text in ["/memory", "/compact keep it", "/clear", "/model opus"] {
        let (s, body) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": text}))).await;
        assert_eq!(s, 400, "{text}");
        assert!(body["error"].as_str().unwrap().contains("Nier"), "{body}");
    }
    assert!(env.engine.names().is_empty());
    say(&env, t, "/some-skill do it").await;
    env.wait_events(t, 2).await;
}

#[tokio::test]
async fn command_list_has_the_natives_and_the_threads_skills_but_never_a_blocked_name() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (s, cold) = env.call("GET", &format!("/api/threads/{t}/commands"), None).await;
    assert_eq!(s, 200);
    let names: Vec<&str> = cold.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"compact") && names.contains(&"rewind") && !names.contains(&"memory"));
    assert!(cold.as_array().unwrap().iter().all(|c| c["kind"] == "nier"));
    say(&env, t, "hello").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", EngineEventKind::Skills { list: vec![("ciel".into(), "Review issues".into()), ("memory".into(), "x".into()), ("compact".into(), "x".into())] });
    let mut warm = json!([]);
    for _ in 0..100 {
        (_, warm) = env.call("GET", &format!("/api/threads/{t}/commands"), None).await;
        if warm.as_array().unwrap().iter().any(|c| c["kind"] == "skill") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let skills: Vec<&serde_json::Value> = warm.as_array().unwrap().iter().filter(|c| c["kind"] == "skill").collect();
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0]["name"], "ciel");
    assert_eq!(skills[0]["desc"], "Review issues");
    assert_eq!(skills[0]["client"], false);
    let (s, _) = env.call("GET", "/api/threads/999/commands", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn command_route_answers_status_and_refuses_the_rest() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (s, out) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "status"}))).await;
    assert_eq!(s, 200);
    assert_eq!(out["done"], true);
    assert!(out["note"].as_str().unwrap().contains("permission mode"), "{out}");
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "memory"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "ciel"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", "/api/threads/999/command", Some(json!({"name": "status"}))).await;
    assert_eq!(s, 404);
}
