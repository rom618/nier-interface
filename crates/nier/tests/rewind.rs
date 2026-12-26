use nier::engine::{Engine, EngineEventKind};
mod common;
use serde_json::json;

async fn say(env: &common::Env, thread: i64, text: &str) -> i64 {
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": text}))).await;
    assert_eq!(s, 200);
    v["event_id"].as_i64().unwrap()
}

async fn rewind(env: &common::Env, thread: i64, event: i64, dry: bool) -> (u16, serde_json::Value) {
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/rewind"), Some(json!({"event_id": event, "dry_run": dry}))).await;
    (s.as_u16(), v)
}

#[tokio::test]
async fn dry_run_counts_and_changes_nothing() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember A").await;
    env.wait_events(t, 2).await;
    let b = say(&env, t, "remember B").await;
    env.wait_events(t, 4).await;
    let before = env.events(t).await;
    let (s, v) = rewind(&env, t, b, true).await;
    assert_eq!(s, 200);
    assert_eq!(v, json!({"dry_run": true, "hidden": 2, "text": "remember B"}));
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/rewind"), Some(json!({"event_id": b}))).await;
    assert_eq!((s.as_u16(), v["dry_run"].clone()), (200, json!(true)));
    assert_eq!(env.events(t).await, before);
    assert_eq!(env.engine.names(), vec!["nier-1".to_string()]);
}

#[tokio::test]
async fn restore_hides_later_messages_and_the_worker_forgets_them() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember A").await;
    env.wait_events(t, 2).await;
    let b = say(&env, t, "remember B").await;
    env.wait_events(t, 4).await;
    say(&env, t, "remember C").await;
    env.wait_events(t, 6).await;
    let (s, v) = rewind(&env, t, b, false).await;
    assert_eq!(s, 200);
    assert_eq!(v, json!({"dry_run": false, "hidden": 4, "text": "remember B"}));
    let events = env.events(t).await;
    let shown: Vec<String> = events.iter().map(|e| format!("{}:{}", e["kind"].as_str().unwrap(), e["body"]["text"].as_str().unwrap_or(""))).collect();
    assert_eq!(shown, vec!["user_text:remember A", "assistant_text:echo: remember A", "marker:Rewound to an earlier message"]);
    assert_eq!(events[2]["body"]["kind"], "rewind");
    assert!(!env.engine.alive(&nier::engine::WorkerHandle { name: "nier-1".into() }).await);
    let first = env.engine.sent("nier-2").remove(0);
    assert!(first.contains("remember A"), "{first}");
    assert!(!first.contains("remember B") && !first.contains("remember C"), "{first}");
    let (s, v) = rewind(&env, t, b, true).await;
    assert_eq!((s, v["error"].is_string()), (404, true));
    say(&env, t, "after").await;
    env.wait_events(t, 5).await;
    let (s, v) = rewind(&env, t, events[0]["id"].as_i64().unwrap(), true).await;
    assert_eq!((s, v["hidden"].clone()), (200, json!(4)));
}

#[tokio::test]
async fn rewind_while_working_is_409() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let a = say(&env, t, "one").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", K::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "sleep 60"}) });
    env.wait_events(t, 3).await;
    let (s, _) = rewind(&env, t, a, false).await;
    assert_eq!(s, 409);
    env.engine.push("nier-1", K::ToolResult { tool_use_id: "t1".into(), content: "ok".into(), is_error: false });
    env.engine.push("nier-1", K::AssistantText { text: "done".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.wait_events(t, 5).await;
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 1)").bind(t).execute(&env.state.pool).await.unwrap();
    let (s, _) = rewind(&env, t, a, false).await;
    assert_eq!(s, 409);
    sqlx::query("UPDATE pending SET answered = 2").execute(&env.state.pool).await.unwrap();
    let (s, _) = rewind(&env, t, a, false).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn rewind_of_something_that_is_not_a_visible_user_message_is_404() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    let events = env.wait_events(t, 2).await;
    let (s, _) = rewind(&env, t, events[1]["id"].as_i64().unwrap(), true).await;
    assert_eq!(s, 404);
    let (s, _) = rewind(&env, t, 9999, true).await;
    assert_eq!(s, 404);
    let (s, _) = rewind(&env, 999, 1, true).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn after_a_rewind_the_workers_history_tools_find_nothing_of_the_rewound_part() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let apple = say(&env, t, "remember apple").await;
    env.wait_events(t, 2).await;
    let banana = say(&env, t, "remember banana").await;
    env.wait_events(t, 4).await;
    let topic = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let before = nier::services::conversation::history_search(&env.state, "banana", None, topic).await.unwrap();
    assert_eq!(before.len(), 2);
    let (s, _) = rewind(&env, t, banana, false).await;
    assert_eq!(s, 200);
    let after = nier::services::conversation::history_search(&env.state, "banana", None, topic).await.unwrap();
    assert!(after.is_empty(), "{after:?}");
    let kept = nier::services::conversation::history_search(&env.state, "apple", None, topic).await.unwrap();
    assert_eq!(kept.len(), 2);
    assert!(nier::services::conversation::history_event(&env.state, banana, topic).await.is_err());
    assert!(nier::services::conversation::history_event(&env.state, apple, topic).await.is_ok());
    let (_, hits) = env.call("GET", "/api/search?q=banana", None).await;
    assert_eq!(hits.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn rewind_while_a_message_is_still_in_its_delivery_lane_is_409() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let a = say(&env, t, "one").await;
    env.wait_events(t, 2).await;
    env.engine.die("nier-1");
    env.engine.set_start_delay(std::time::Duration::from_millis(500));
    say(&env, t, "queued behind a slow start").await;
    let (s, v) = rewind(&env, t, a, false).await;
    assert_eq!(s, 409, "{v}");
    env.settle(t).await;
    env.wait_events(t, 4).await;
    let (s, _) = rewind(&env, t, a, false).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn a_rewound_restart_keeps_the_handoff_written_before_the_rewound_part() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember A").await;
    env.wait_events(t, 2).await;
    assert_eq!(nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    let b = say(&env, t, "remember B").await;
    env.wait_events(t, 5).await;
    env.settle(t).await;
    let (s, _) = rewind(&env, t, b, false).await;
    assert_eq!(s, 200);
    let first = env.engine.sent("nier-3").remove(0);
    assert!(first.contains("fake conversation state") && first.contains("remember A"), "{first}");
    assert!(!first.contains("remember B"), "{first}");
}

#[tokio::test]
async fn a_handoff_written_after_the_rewound_message_is_skipped() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember A").await;
    env.wait_events(t, 2).await;
    let b = say(&env, t, "remember B").await;
    env.wait_events(t, 4).await;
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    let (s, _) = rewind(&env, t, b, false).await;
    assert_eq!(s, 200);
    let first = env.engine.sent("nier-2").remove(0);
    assert!(first.contains("remember A") && !first.contains("fake conversation state") && !first.contains("remember B"), "{first}");
}

#[tokio::test]
async fn a_handoff_written_after_the_rewind_is_used_at_the_next_restart() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember A").await;
    env.wait_events(t, 2).await;
    let b = say(&env, t, "remember B").await;
    env.wait_events(t, 4).await;
    let (s, _) = rewind(&env, t, b, false).await;
    assert_eq!(s, 200);
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    say(&env, t, "remember C").await;
    env.wait_events(t, 5).await;
    env.settle(t).await;
    assert_eq!(nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    say(&env, t, "remember D").await;
    env.settle(t).await;
    let first = env.engine.sent("nier-3").remove(0);
    assert!(first.contains("fake conversation state") && first.contains("remember C") && !first.contains("remember B"), "{first}");
}

#[tokio::test]
async fn a_task_created_after_the_cut_is_hidden_after_a_rewind() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember A").await;
    env.wait_events(t, 2).await;
    let b = say(&env, t, "remember B").await;
    env.wait_events(t, 4).await;
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "c1".into(), name: "TaskCreate".into(), input: json!({"subject": "late"}) });
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "c1".into(), content: "Task #1 created successfully: late".into(), is_error: false });
    env.wait_events(t, 6).await;
    for _ in 0..200 {
        let (_, v) = env.call("GET", &format!("/api/threads/{t}/tasks"), None).await;
        if v.as_array().is_some_and(|a| a.len() == 1) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.settle(t).await;
    let mut status = 409;
    for _ in 0..200 {
        status = rewind(&env, t, b, false).await.0;
        if status == 200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(status, 200);
    let (_, v) = env.call("GET", &format!("/api/threads/{t}/tasks"), None).await;
    assert_eq!(v, json!([]));
}
