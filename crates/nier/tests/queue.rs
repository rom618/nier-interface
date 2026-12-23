mod common;
use nier::engine::{EngineEventKind, InputBox};
use nier::services::ports::WorkerControl;
use nier::services::bugs::BugKind;
use serde_json::json;

async fn holding_env() -> common::Env {
    common::env_with(|c| c.hold_engines = vec!["claude-code".into()]).await
}

async fn busy_thread(env: &common::Env) -> (i64, String) {
    let thread = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let name = env.engine.names()[0].clone();
    env.engine.push(&name, EngineEventKind::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "sleep 5"}) });
    env.wait_events(thread, 3).await;
    (thread, name)
}

async fn say(env: &common::Env, thread: i64, text: &str, now: Option<bool>) -> serde_json::Value {
    let mut body = json!({"text": text});
    if let Some(n) = now {
        body["now"] = json!(n);
    }
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(body)).await;
    assert_eq!(s, 200, "{v}");
    v
}

fn end_turn(env: &common::Env, name: &str) {
    env.engine.push(name, EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "done".into(), is_error: false });
    env.engine.push(name, EngineEventKind::AssistantText { text: "finished".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.engine.push(name, EngineEventKind::TurnEnd);
}

async fn held(env: &common::Env, thread: i64) -> Vec<serde_json::Value> {
    let (s, v) = env.call("GET", &format!("/api/threads/{thread}/held"), None).await;
    assert_eq!(s, 200);
    v.as_array().unwrap().clone()
}

#[tokio::test]
async fn a_message_during_a_turn_is_held_not_pasted() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    let out = say(&env, thread, "second thing", None).await;
    assert!(out["held_id"].as_i64().is_some() && out.get("event_id").is_none(), "{out}");
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert_eq!(env.engine.sent(&name).len(), pasted);
    assert_eq!(held(&env, thread).await.iter().map(|h| h["text"].as_str().unwrap()).collect::<Vec<_>>(), ["second thing"]);
    assert!(env.events(thread).await.iter().all(|e| e["body"]["text"] != "second thing"));
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(snap[thread.to_string()]["hold"], true);
}

#[tokio::test]
async fn an_engine_without_steer_holds_without_being_listed() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "agy"}))).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 3).await;
    env.settle(thread).await;
    let name = env.engine.names()[0].clone();
    assert_eq!(name, "nier-agy-1");
    env.engine.push(&name, EngineEventKind::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "sleep 5"}) });
    env.wait_events(thread, 4).await;
    let out = say(&env, thread, "second thing", None).await;
    assert!(out["held_id"].as_i64().is_some(), "{out}");
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(snap[thread.to_string()]["hold"], true);
    let pasted = env.engine.sent(&name).len();
    end_turn(&env, &name);
    let sent = env.wait_sent(&name, pasted + 1).await;
    assert_eq!(sent[pasted], "second thing");
}

#[tokio::test]
async fn an_engine_with_steer_is_not_held_unless_listed() {
    let env = common::env().await;
    let (thread, _) = busy_thread(&env).await;
    let out = say(&env, thread, "second thing", None).await;
    assert!(out["event_id"].as_i64().is_some(), "{out}");
}

#[tokio::test]
async fn turn_end_sends_held_messages_as_one() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    say(&env, thread, "first", None).await;
    say(&env, thread, "second", None).await;
    assert_eq!(held(&env, thread).await.len(), 2);
    end_turn(&env, &name);
    let sent = env.wait_sent(&name, pasted + 1).await;
    assert_eq!(sent[pasted], "first\n\nsecond");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(env.engine.sent(&name).len(), pasted + 1);
    assert!(held(&env, thread).await.is_empty());
    let users: Vec<String> = env.events(thread).await.iter().filter(|e| e["kind"] == "user_text").map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect();
    assert_eq!(users, ["hi", "first\n\nsecond"]);
}

#[tokio::test]
async fn take_back_returns_the_text_and_sends_nothing() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    let id = say(&env, thread, "oops", None).await["held_id"].as_i64().unwrap();
    let (s, v) = env.call("DELETE", &format!("/api/threads/{thread}/held/{id}"), None).await;
    assert_eq!((s.as_u16(), v["text"].as_str()), (200, Some("oops")));
    end_turn(&env, &name);
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    assert_eq!(env.engine.sent(&name).len(), pasted);
    assert!(env.events(thread).await.iter().all(|e| e["body"]["text"] != "oops"));
}

#[tokio::test]
async fn take_back_after_send_is_409() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    let id = say(&env, thread, "late", None).await["held_id"].as_i64().unwrap();
    end_turn(&env, &name);
    env.wait_sent(&name, pasted + 1).await;
    let (s, v) = env.call("DELETE", &format!("/api/threads/{thread}/held/{id}"), None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("already sent")));
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/held/send"), None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("nothing is queued")));
}

#[tokio::test]
async fn send_now_pastes_during_the_turn() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    let out = say(&env, thread, "right away", Some(true)).await;
    assert!(out["event_id"].as_i64().is_some() && out.get("held_id").is_none());
    assert_eq!(env.wait_sent(&name, pasted + 1).await[pasted], "right away");
}

#[tokio::test]
async fn held_send_pastes_everything_held_at_once_during_the_turn() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    say(&env, thread, "one", None).await;
    say(&env, thread, "two", None).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/held/send"), None).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["event_id"].as_i64().is_some());
    assert_eq!(env.wait_sent(&name, pasted + 1).await[pasted], "one\n\ntwo");
    assert!(held(&env, thread).await.is_empty());
}

#[tokio::test]
async fn interrupt_sends_held() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    say(&env, thread, "after the esc", None).await;
    env.engine.push(&name, EngineEventKind::UserText { text: "[Request interrupted by user for tool use]".into() });
    assert_eq!(env.wait_sent(&name, pasted + 1).await[pasted], "after the esc");
}

#[tokio::test]
async fn engines_not_listed_never_hold() {
    let env = common::env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    let out = say(&env, thread, "straight", None).await;
    assert!(out["event_id"].as_i64().is_some());
    env.wait_sent(&name, pasted + 1).await;
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(snap[thread.to_string()]["hold"], false);
}

#[tokio::test]
async fn shell_commands_are_never_held() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    assert!(say(&env, thread, "!ls", None).await["event_id"].as_i64().is_some());
    env.wait_sent(&name, pasted + 1).await;
}

#[tokio::test]
async fn missed_turn_end_is_caught_by_the_sweeper_and_reported() {
    let env = common::env_with(|c| {
        c.hold_engines = vec!["claude-code".into()];
        c.held_flush_secs = 1;
    })
    .await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    say(&env, thread, "stuck behind a missed end", None).await;
    env.engine.push(&name, EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "done".into(), is_error: false });
    env.engine.push(&name, EngineEventKind::AssistantText { text: "finished".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.wait_events(thread, 5).await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms()).await;
    assert_eq!(held(&env, thread).await.len(), 1);
    assert_eq!(env.sink.count_of(BugKind::HeldFlushedLate), 0);
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2000).await;
    assert_eq!(env.wait_sent(&name, pasted + 1).await[pasted], "stuck behind a missed end");
    assert_eq!(env.sink.count_of(BugKind::HeldFlushedLate), 1);
    assert!(held(&env, thread).await.is_empty());
}

#[tokio::test]
async fn a_message_behind_one_still_being_delivered_is_held_in_order() {
    let env = holding_env().await;
    env.engine.set_start_delay(std::time::Duration::from_millis(400));
    let thread = env.new_thread("job").await;
    say(&env, thread, "first", None).await;
    let out = say(&env, thread, "second", None).await;
    assert!(out["held_id"].as_i64().is_some(), "{out}");
    let name = loop {
        if let Some(n) = env.engine.names().first() {
            break n.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    let sent = env.wait_sent(&name, 3).await;
    assert!(sent[1].ends_with("first") || sent[1] == "first", "{sent:?}");
    assert_eq!(sent[2], "second");
}

#[tokio::test]
async fn held_messages_stay_until_they_are_sent() {
    let env = common::env_with(|c| {
        c.hold_engines = vec!["claude-code".into()];
        c.held_flush_secs = 0;
    })
    .await;
    let thread = env.new_thread("job").await;
    let id = nier::db::held::insert(&env.state.pool, thread, "keep me", 1, None).await.unwrap();
    sqlx::query("UPDATE threads SET state = 'done' WHERE id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/held/send"), None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("thread is done")));
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await;
    let rows = held(&env, thread).await;
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0]["id"].as_i64(), rows[0]["text"].as_str()), (Some(id), Some("keep me")), "the same row, never deleted and re-inserted");
}

#[tokio::test]
async fn a_held_message_being_sent_cannot_be_taken_back_or_sent_twice() {
    let env = holding_env().await;
    let (thread, _) = busy_thread(&env).await;
    let id = say(&env, thread, "in flight", None).await["held_id"].as_i64().unwrap();
    let rows = nier::db::held::list(&env.state.pool, thread).await.unwrap();
    let taken = env.state.lanes.take_held(rows.clone());
    assert_eq!(taken.len(), 1);
    assert!(env.state.lanes.take_held(rows).is_empty());
    assert!(held(&env, thread).await.is_empty(), "a message being sent is no longer listed as held");
    let (s, v) = env.call("DELETE", &format!("/api/threads/{thread}/held/{id}"), None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("already sent")));
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/held/send"), None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("nothing is queued")));
    env.state.lanes.untake_held(&taken);
    assert_eq!(held(&env, thread).await.len(), 1);
}

async fn open_form(env: &common::Env, thread: i64, kind: &str, payload: serde_json::Value) -> i64 {
    nier::services::pending::open(&env.state, thread, None, kind, &payload).await.unwrap()
}

#[tokio::test]
async fn uc_takeover_3_a_message_over_a_button_question_is_never_held_and_carries_its_text() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    let id = open_form(&env, thread, "question", json!({"verb": "question", "text": "Which db?", "choices": []})).await;
    let out = say(&env, thread, "stop, use sqlite", None).await;
    assert!(out["event_id"].as_i64().is_some() && out.get("held_id").is_none(), "{out}");
    assert_eq!(out["overtaken"], json!([id]));
    let sent = env.wait_sent(&name, pasted + 1).await;
    assert!(sent[pasted].contains("stop, use sqlite") && sent[pasted].contains(&format!("Question #{id} was: \"Which db?\"")), "{}", sent[pasted]);
    let (_, items) = env.call("GET", "/api/items", None).await;
    assert!(items.as_array().unwrap().iter().all(|i| i["blocking"] != true), "{items}");
    let again = say(&env, thread, "second", None).await;
    assert!(again.get("overtaken").is_none(), "{again}");
}

#[tokio::test]
async fn uc_takeover_6_shell_and_skill_messages_close_forms_and_native_commands_refuse() {
    let env = holding_env().await;
    let (thread, _name) = busy_thread(&env).await;
    open_form(&env, thread, "permission", json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).await;
    for name in ["compact", "clear"] {
        let (s, v) = env.call("POST", &format!("/api/threads/{thread}/command"), Some(json!({"name": name}))).await;
        assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("answer or close the form first")), "{name}");
    }
    let (_, open) = env.call("GET", "/api/pending", None).await;
    assert_eq!(open.as_array().unwrap().len(), 1);
    let out = say(&env, thread, "/dataviz hi", None).await;
    assert_eq!(out["overtaken"].as_array().unwrap().len(), 1);
    open_form(&env, thread, "permission", json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).await;
    let out = say(&env, thread, "!ls", None).await;
    assert_eq!(out["overtaken"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_message_to_a_done_thread_closes_no_form() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    let id = open_form(&env, thread, "question", json!({"verb": "question", "text": "Which db?"})).await;
    sqlx::query("UPDATE threads SET state = 'done' WHERE id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hello"}))).await;
    assert_eq!(s.as_u16(), 409);
    let (_, open) = env.call("GET", "/api/pending", None).await;
    assert_eq!(open[0]["id"], id);
}

#[tokio::test]
async fn a_message_is_held_while_a_dialog_is_open_and_sent_when_it_is_answered() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    end_turn(&env, &name);
    env.idle(thread).await;
    let pasted = env.engine.sent(&name).len();
    env.engine.set_input_box(&name, InputBox::Dialog);
    let out = say(&env, thread, "after the dialog", None).await;
    assert!(out["held_id"].as_i64().is_some(), "{out}");
    assert_eq!(env.engine.sent(&name).len(), pasted);
    env.engine.set_input_box(&name, InputBox::Text(String::new()));
    env.engine.push(&name, EngineEventKind::ToolCall { id: "t2".into(), name: "Bash".into(), input: json!({"command": "true"}) });
    env.engine.push(&name, EngineEventKind::ToolResult { tool_use_id: "t2".into(), content: "done".into(), is_error: false });
    env.engine.push(&name, EngineEventKind::TurnEnd);
    let sent = env.wait_sent(&name, pasted + 1).await;
    assert_eq!(sent[pasted], "after the dialog");
    common::wait_for("the held list to empty", async || held(&env, thread).await.is_empty()).await;
}

#[tokio::test]
async fn a_message_is_never_marked_delivered_while_a_dialog_is_open() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    end_turn(&env, &name);
    env.idle(thread).await;
    let pasted = env.engine.sent(&name).len();
    env.engine.set_input_box(&name, InputBox::Dialog);
    let event = env.state.send_from_app(thread, "into the dialog").await.unwrap();
    let e = env.wait_delivery(thread, event.id, "failed").await;
    assert_eq!(e["body"]["error"], nier::services::conversation::WHY_DIALOG_OPEN);
    assert_eq!(env.engine.sent(&name).len(), pasted);
}

#[tokio::test]
async fn a_held_message_retried_with_its_client_id_stays_one_held_row_then_one_event() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let path = format!("/api/threads/{thread}/messages");
    let (_, first) = env.call("POST", &path, Some(json!({"text": "later", "client_id": "h1"}))).await;
    let (_, again) = env.call("POST", &path, Some(json!({"text": "later", "client_id": "h1"}))).await;
    assert!(first["held_id"].as_i64().is_some());
    assert_eq!(first["held_id"], again["held_id"]);
    assert_eq!(held(&env, thread).await.len(), 1);
    let pasted = env.engine.sent(&name).len();
    end_turn(&env, &name);
    env.wait_sent(&name, pasted + 1).await;
    wait_for_empty_held(&env, thread).await;
    let (_, after) = env.call("POST", &path, Some(json!({"text": "later", "client_id": "h1"}))).await;
    assert!(after["event_id"].as_i64().is_some(), "{after}");
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert_eq!(env.engine.sent(&name).len(), pasted + 1);
    assert_eq!(env.events(thread).await.iter().filter(|e| e["body"]["text"] == "later").count(), 1);
}

async fn wait_for_empty_held(env: &common::Env, thread: i64) {
    common::wait_for("the held list emptying", async || held(env, thread).await.is_empty()).await;
}

#[tokio::test]
async fn a_held_copy_of_a_message_already_sent_is_dropped_and_its_neighbour_still_goes() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let path = format!("/api/threads/{thread}/messages");
    let pasted = env.engine.sent(&name).len();
    let (_, sent) = env.call("POST", &path, Some(json!({"text": "c text", "client_id": "c", "now": true}))).await;
    assert!(sent["event_id"].as_i64().is_some(), "{sent}");
    env.wait_sent(&name, pasted + 1).await;
    nier::db::held::insert(&env.state.pool, thread, "a text", nier::db::now_ms(), None).await.unwrap();
    nier::db::held::insert(&env.state.pool, thread, "c text", nier::db::now_ms(), Some("c")).await.unwrap();
    env.call("POST", &format!("/api/threads/{thread}/held/send"), None).await;
    let sent = env.wait_sent(&name, pasted + 2).await;
    assert_eq!(sent[pasted + 1], "a text");
    wait_for_empty_held(&env, thread).await;
    assert_eq!(env.events(thread).await.iter().filter(|e| e["body"]["text"] == "a text").count(), 1);
    assert_eq!(env.events(thread).await.iter().filter(|e| e["body"]["text"] == "c text").count(), 1);
}

#[tokio::test]
async fn a_merge_that_hits_a_message_sent_meanwhile_keeps_the_other_held_rows() {
    let env = holding_env().await;
    let (thread, name) = busy_thread(&env).await;
    let pasted = env.engine.sent(&name).len();
    nier::db::held::insert(&env.state.pool, thread, "b text", nier::db::now_ms(), None).await.unwrap();
    nier::db::held::insert(&env.state.pool, thread, "a text", nier::db::now_ms(), Some("a")).await.unwrap();
    let rows = env.state.lanes.take_held(nier::db::held::list(&env.state.pool, thread).await.unwrap());
    assert_eq!(rows.len(), 2);
    let (_, duplicate) = env.state.send_message_ids(thread, "a text", &["a".to_string()]).await.unwrap();
    assert!(!duplicate);
    env.wait_sent(&name, pasted + 1).await;
    assert!(nier::services::delivery::flush_taken(&env.state, thread, rows).await);
    let left = held(&env, thread).await;
    assert_eq!(left.iter().map(|h| h["text"].as_str().unwrap()).collect::<Vec<_>>(), ["b text"]);
    end_turn(&env, &name);
    let all = env.wait_sent(&name, pasted + 2).await;
    assert_eq!(all[pasted + 1], "b text");
    wait_for_empty_held(&env, thread).await;
    assert_eq!(env.events(thread).await.iter().filter(|e| e["body"]["text"] == "b text").count(), 1);
    assert_eq!(env.events(thread).await.iter().filter(|e| e["body"]["text"] == "a text").count(), 1);
}
