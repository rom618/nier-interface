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

fn shown(events: &[serde_json::Value]) -> Vec<String> {
    events.iter().map(|e| format!("{}:{}", e["kind"].as_str().unwrap(), e["body"]["text"].as_str().unwrap_or(""))).collect()
}

async fn command(env: &common::Env, thread: i64, name: &str, arg: Option<&str>) -> (u16, serde_json::Value) {
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/command"), Some(json!({"name": name, "arg": arg}))).await;
    (s.as_u16(), v)
}

#[tokio::test]
async fn compact_while_working_is_409() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hello").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    say(&env, t, "think hard").await;
    env.wait_events(t, 3).await;
    let (s, v) = command(&env, t, "compact", None).await;
    assert_eq!(s, 409);
    assert_eq!(v["error"], "the agent is working; run /compact when it is idle");
    assert!(!env.engine.sent("nier-1").iter().any(|m| m.starts_with("/compact")));
    let (s, _) = command(&env, t, "clear", None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn compact_without_a_worker_is_409() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (s, _) = command(&env, t, "compact", None).await;
    assert_eq!(s, 409);
    assert!(env.engine.names().is_empty());
}

#[tokio::test]
async fn compact_when_idle_sends_it_and_the_marker_shows() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hello").await;
    env.wait_events(t, 2).await;
    let (s, v) = command(&env, t, "compact", Some("keep the numbers")).await;
    assert_eq!((s, v["done"].clone()), (200, json!(true)));
    let events = env.wait_events(t, 3).await;
    assert_eq!(shown(&events)[2], "marker:Conversation compacted");
    assert_eq!(events[2]["body"]["kind"], "compact");
    assert_eq!(env.engine.sent("nier-1").last().unwrap(), "/compact keep the numbers");
    assert!(!shown(&events).iter().any(|e| e.contains("/compact")));
    let (s, _) = command(&env, t, "compact", None).await;
    assert_eq!(s, 200);
    assert_eq!(env.engine.sent("nier-1").last().unwrap(), "/compact");
    say(&env, t, "after").await;
    let events = env.wait_events(t, 6).await;
    assert_eq!(shown(&events)[5], "assistant_text:echo: after");
}

#[tokio::test]
async fn a_compact_without_a_boundary_is_reported_by_the_sweeper() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hello").await;
    env.wait_events(t, 2).await;
    command(&env, t, "compact", None).await;
    env.wait_events(t, 3).await;
    let running = env.state.workers.get(t).unwrap();
    running.status.lock().unwrap().compacting_since = Some(nier::db::now_ms() - 11 * 60_000);
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms()).await;
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::CompactNoBoundary), 1);
    assert!(running.status.lock().unwrap().compacting_since.is_none());
}

#[tokio::test]
async fn clear_stops_without_handoff_and_the_next_worker_has_no_old_tail() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "the code word is walnut").await;
    env.wait_events(t, 2).await;
    let (s, v) = command(&env, t, "clear", None).await;
    assert_eq!((s, v["done"].clone()), (200, json!(true)));
    let events = env.events(t).await;
    assert_eq!(shown(&events), vec!["user_text:the code word is walnut", "assistant_text:echo: the code word is walnut", "marker:Context cleared"]);
    assert_eq!(events[2]["body"]["kind"], "clear");
    assert_eq!(env.state.workers.len(), 0);
    assert!(!env.engine.sent("nier-1").iter().any(|m| m.contains("handoff.")));
    let folder = env.topic_folder("job").await;
    assert!(nier::services::bootstrap::latest_handoff(&folder, t, None).is_none());
    say(&env, t, "what is the code word?").await;
    env.wait_events(t, 5).await;
    let first = env.engine.sent("nier-2").remove(0);
    assert!(!first.contains("walnut"), "{first}");
    assert!(env.sink.kinds().is_empty(), "{:?}", env.sink.kinds());
    let events = env.events(t).await;
    assert_eq!(events.len(), 5);
}
