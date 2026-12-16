mod common;
use nier::db::workers as workers_q;
use nier::services::buttons;
use serde_json::{Value, json};

async fn topic(env: &common::Env, name: &str, kind: &str) -> (i64, i64) {
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": kind}))).await;
    assert_eq!(s, 200, "{t}");
    (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

async fn say(env: &common::Env, thread: i64, text: &str) {
    let n = env.events(thread).await.len();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": text}))).await;
    env.wait_events(thread, n + 2).await;
    env.settle(thread).await;
    for _ in 0..400 {
        if env.state.workers.get(thread).is_none_or(|w| !w.status.lock().unwrap().working) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the turn of thread {thread} did not end");
}

async fn split(env: &common::Env, topic: i64, parts: Value, dry_run: bool) -> (u16, Value) {
    let (s, v) = env.call("POST", &format!("/api/topics/{topic}/split"), Some(json!({"parts": parts, "dry_run": dry_run}))).await;
    (s.as_u16(), v)
}

async fn undo(env: &common::Env, id: i64) -> (u16, Value) {
    let (s, v) = env.call("POST", &format!("/api/sort/applied/{id}/undo"), Some(json!({"dry_run": false}))).await;
    (s.as_u16(), v)
}

async fn talk(env: &common::Env, thread: i64) -> Vec<(i64, i64)> {
    env.events(thread).await.iter().filter(|e| e["kind"] == "user_text" || e["kind"] == "assistant_text").map(|e| (e["id"].as_i64().unwrap(), e["seq"].as_i64().unwrap())).collect()
}

async fn topic_json(env: &common::Env, id: i64) -> Value {
    let (_, list) = env.call("GET", "/api/topics", None).await;
    list.as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone()
}

fn thread_ids(t: &Value) -> Vec<i64> {
    t["threads"].as_array().unwrap().iter().map(|x| x["id"].as_i64().unwrap()).collect()
}

async fn area_with_two_threads(env: &common::Env) -> (i64, i64, i64) {
    let (area, first) = topic(env, "area", "area").await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "second", "kind": "area", "parent_topic": area}))).await;
    assert_eq!(s, 200, "{t}");
    (area, first, t["threads"][1]["id"].as_i64().unwrap())
}

#[tokio::test]
async fn uc_split_4_a_split_moves_a_thread_with_its_items_and_undo_brings_it_back() {
    let env = common::env().await;
    let (area, first, second) = area_with_two_threads(&env).await;
    let n = nier::db::items::NewItem { kind: "later".into(), short: "x".into(), text: "renew".into(), topic_id: Some(area), thread_id: Some(second), allow_other: true, ..Default::default() };
    let item = nier::services::items::create(&env.state, n).await.unwrap().id;

    let (s, v) = split(&env, area, json!([{"name": "second-topic", "goal": "the second part", "threads": [second]}]), true).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["summary"], "creates the topic second-topic; 1 thread moved");
    assert!(v["plan"].as_array().unwrap().iter().any(|l| l == "move the thread second with 1 item into second-topic"), "{v}");
    assert!(v["id"].is_null());
    assert_eq!(thread_ids(&topic_json(&env, area).await), vec![first, second], "a dry run changes nothing");

    let (s, v) = split(&env, area, json!([{"name": "second-topic", "goal": "the second part", "threads": [second]}]), false).await;
    assert_eq!(s, 200, "{v}");
    let applied = v["id"].as_i64().unwrap();
    let made = v["topics"][0]["topic_id"].as_i64().unwrap();
    assert_eq!(v["topics"][0]["thread_id"].as_i64(), Some(second));
    assert_eq!(thread_ids(&topic_json(&env, area).await), vec![first]);
    let new = topic_json(&env, made).await;
    assert_eq!((thread_ids(&new), new["goal"].as_str(), new["kind"].as_str()), (vec![second], Some("the second part"), Some("task")));
    let (_, items) = env.call("GET", &format!("/api/items?topic={made}"), None).await;
    assert_eq!(items[0]["id"].as_i64(), Some(item));
    assert!(env.topic_folder("second-topic").await.join("in").is_dir(), "the new topic has its folder layout");
    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    assert_eq!((list[0]["action"].as_str(), list[0]["summary"].as_str()), (Some("split"), Some("created the topic second-topic; 1 thread moved")));

    let (s, u) = env.call("POST", &format!("/api/sort/applied/{applied}/undo"), Some(json!({"dry_run": true}))).await;
    assert_eq!(s, 200, "{u}");
    assert_eq!(u["changes"][0], "move 1 thread back to area");
    let (s, u) = undo(&env, applied).await;
    assert_eq!(s, 200, "{u}");
    assert_eq!(thread_ids(&topic_json(&env, area).await), vec![first, second]);
    assert_eq!(topic_json(&env, made).await["state"], "archived");
    let (_, items) = env.call("GET", &format!("/api/items?topic={area}"), None).await;
    assert!(items.as_array().unwrap().iter().any(|i| i["id"] == item));
    assert_eq!(undo(&env, applied).await.0, 409, "already undone");
}

#[tokio::test]
async fn uc_split_5_splitting_out_the_only_thread_archives_the_source_and_hands_its_slot_over() {
    let env = common::env().await;
    let (solo, thread) = topic(&env, "solo", "task").await;
    nier::services::slots::place(&env.state, solo, 3).await.unwrap();
    let (s, v) = split(&env, solo, json!([{"name": "solo-renamed", "threads": [thread]}]), false).await;
    assert_eq!(s, 200, "{v}");
    let made = v["topics"][0]["topic_id"].as_i64().unwrap();
    let old = topic_json(&env, solo).await;
    assert_eq!(old["state"], "archived");
    assert_eq!(old["moved_to"], json!({"topic_id": made, "thread_id": thread}));
    let (_, slots) = env.call("GET", "/api/slots", None).await;
    assert_eq!(slots["slots"][2].as_i64(), Some(made), "{slots}");
    let (s, u) = undo(&env, v["id"].as_i64().unwrap()).await;
    assert_eq!(s, 200, "{u}");
    let old = topic_json(&env, solo).await;
    assert_eq!((old["state"].as_str(), thread_ids(&old)), (Some("active"), vec![thread]));
    let (_, slots) = env.call("GET", "/api/slots", None).await;
    assert_eq!(slots["slots"][2].as_i64(), Some(solo), "the slot comes back: {slots}");
}

#[tokio::test]
async fn uc_split_6_a_message_range_becomes_the_first_thread_of_the_new_topic() {
    let env = common::env().await;
    let (big, thread) = topic(&env, "big", "task").await;
    for text in ["one", "two", "three"] {
        say(&env, thread, text).await;
    }
    let before = talk(&env, thread).await;
    let from = env.events(thread).await.into_iter().find(|e| e["kind"] == "user_text" && e["body"]["text"] == "two").unwrap();
    let from_seq = from["seq"].as_i64().unwrap();
    let kept: Vec<i64> = before.iter().filter(|(_, seq)| *seq < from_seq).map(|(id, _)| *id).collect();
    let moved: Vec<i64> = before.iter().filter(|(_, seq)| *seq >= from_seq).map(|(id, _)| *id).collect();
    assert!(!kept.is_empty() && moved.len() >= 2, "{before:?}");

    let (s, v) = split(&env, big, json!([{"name": "big-two", "range": {"thread_id": thread, "from_event": from["id"]}}]), false).await;
    assert_eq!(s, 200, "{v}");
    let new_thread = v["topics"][0]["thread_id"].as_i64().unwrap();
    assert_ne!(new_thread, thread);
    assert_eq!(talk(&env, thread).await.iter().map(|(id, _)| *id).collect::<Vec<_>>(), kept);
    let there = talk(&env, new_thread).await;
    assert_eq!(there.iter().map(|(id, _)| *id).collect::<Vec<_>>(), moved);
    assert_eq!(there[0].1, 1, "the new thread numbers its messages from 1");
    assert_eq!(topic_json(&env, big).await["state"], "active", "the source keeps its thread");

    let (s, u) = undo(&env, v["id"].as_i64().unwrap()).await;
    assert_eq!(s, 200, "{u}");
    assert_eq!(talk(&env, thread).await, before);
}

#[tokio::test]
async fn uc_split_7_undo_is_refused_once_either_side_has_new_messages() {
    let env = common::env().await;
    let (big, thread) = topic(&env, "big", "task").await;
    say(&env, thread, "one").await;
    say(&env, thread, "two").await;
    let from = env.events(thread).await.into_iter().find(|e| e["body"]["text"] == "two").unwrap();
    let (_, v) = split(&env, big, json!([{"name": "big-two", "range": {"thread_id": thread, "from_event": from["id"]}}]), false).await;
    let new_thread = v["topics"][0]["thread_id"].as_i64().unwrap();
    say(&env, new_thread, "more in the new topic").await;
    let (s, u) = undo(&env, v["id"].as_i64().unwrap()).await;
    assert_eq!(s, 409, "{u}");

    let (big2, thread2) = topic(&env, "big2", "task").await;
    for text in ["one", "two", "three", "four"] {
        say(&env, thread2, text).await;
    }
    let last_seq = talk(&env, thread2).await.last().unwrap().1;
    let from = env.events(thread2).await.into_iter().find(|e| e["body"]["text"] == "two").unwrap();
    let (_, v) = split(&env, big2, json!([{"name": "big2-two", "range": {"thread_id": thread2, "from_event": from["id"]}}]), false).await;
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json) VALUES (?, ?, 1, 'notice', 'system', '{}')").bind(thread2).bind(last_seq).execute(&env.state.pool).await.unwrap();
    let (s, u) = undo(&env, v["id"].as_i64().unwrap()).await;
    assert_eq!(s, 409, "a message of the source now holds a place the range had: {u}");
}

#[tokio::test]
async fn uc_split_7_a_late_internal_event_of_the_retired_worker_does_not_block_undo() {
    let env = common::env().await;
    let (big, thread) = topic(&env, "big", "task").await;
    for text in ["one", "two", "three", "four"] {
        say(&env, thread, text).await;
    }
    let before = talk(&env, thread).await;
    let last_seq = before.last().unwrap().1;
    let from = env.events(thread).await.into_iter().find(|e| e["body"]["text"] == "two").unwrap();
    let (_, v) = split(&env, big, json!([{"name": "big-two", "range": {"thread_id": thread, "from_event": from["id"]}}]), false).await;
    let late: i64 = sqlx::query_scalar("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal) VALUES (?, ?, 1, 'usage', 'assistant', '{}', 1) RETURNING id").bind(thread).bind(last_seq).fetch_one(&env.state.pool).await.unwrap();
    let (s, u) = undo(&env, v["id"].as_i64().unwrap()).await;
    assert_eq!(s, 200, "a hidden event written after the split is not a new message: {u}");
    assert_eq!(talk(&env, thread).await, before);
    let seq: i64 = sqlx::query_scalar("SELECT seq FROM events WHERE id = ?").bind(late).fetch_one(&env.state.pool).await.unwrap();
    assert!(seq > last_seq, "the late event goes after the messages put back");
}

#[tokio::test]
async fn uc_split_8_bad_splits_are_refused_and_change_nothing() {
    let env = common::env().await;
    let (area, first, second) = area_with_two_threads(&env).await;
    let (_, other_thread) = topic(&env, "other", "task").await;
    for (parts, code) in [
        (json!([]), 400),
        (json!([{"name": "x", "threads": [other_thread]}]), 400),
        (json!([{"name": "x", "threads": [second]}, {"name": "y", "threads": [second]}]), 400),
        (json!([{"name": "x"}, {"name": "X"}]), 400),
        (json!([{"name": "other", "threads": [second]}]), 409),
        (json!([{"name": "x", "threads": [second], "range": {"thread_id": second, "from_event": 1}}]), 400),
        (json!([{"name": "x", "range": {"thread_id": first, "from_event": 999999}}]), 400),
    ] {
        let (s, v) = split(&env, area, parts.clone(), false).await;
        assert_eq!(s, code, "{parts} -> {v}");
    }
    assert_eq!(thread_ids(&topic_json(&env, area).await), vec![first, second]);
    assert_eq!(split(&env, 9999, json!([{"name": "x"}]), true).await.0, 404);
}

#[tokio::test]
async fn uc_split_9_an_accepted_split_proposal_moves_the_threads_it_names() {
    let env = common::env().await;
    let (area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "hi").await;
    let worker = workers_q::live_for_thread(&env.state.pool, first).await.unwrap().unwrap();
    let out = buttons::press(&env.state, &worker, "propose-split", "second is its own subject", Some(json!({"parts": [{"name": "second-own", "threads": [second]}]}))).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let (s, p) = env.call("GET", &format!("/api/items/{item}/preview"), None).await;
    assert_eq!(s, 200);
    assert_eq!(p["summary"], "creates the topic second-own; 1 thread moved");
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "accept"}))).await;
    assert_eq!(s, 200, "{v}");
    let made = v["result"]["topic_id"].as_i64().unwrap();
    assert_eq!((v["result"]["name"].as_str(), v["result"]["thread_id"].as_i64()), (Some("second-own"), Some(second)));
    assert_eq!(thread_ids(&topic_json(&env, made).await), vec![second]);
    assert_eq!(thread_ids(&topic_json(&env, area).await), vec![first]);
    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    assert_eq!(list[0]["action"], "split");
}

#[tokio::test]
async fn a_split_keeps_the_engines_of_the_threads_and_gives_the_new_topic_the_source_default() {
    let env = common::env().await;
    let (_, area) = env.call("POST", "/api/topics", Some(json!({"name": "area", "kind": "area", "engine": "agy"}))).await;
    let area_id = area["id"].as_i64().unwrap();
    let (_, with_second) = env.call("POST", "/api/topics", Some(json!({"name": "second", "kind": "area", "parent_topic": area_id, "engine": "codex"}))).await;
    let second = with_second["threads"][1]["id"].as_i64().unwrap();
    let (s, v) = split(&env, area_id, json!([{"name": "moved", "threads": [second]}]), false).await;
    assert_eq!(s, 200, "{v}");
    let new_topic = v["topics"][0]["topic_id"].as_i64().unwrap();
    let t = topic_json(&env, new_topic).await;
    assert_eq!(t["default_engine"], "agy");
    let moved = nier::db::topics::get_thread(&env.state.pool, second).await.unwrap().unwrap();
    assert_eq!((moved.topic_id, moved.engine.as_str()), (new_topic, "codex"));

    let (big, thread) = topic(&env, "big", "task").await;
    nier::db::topics::set_thread_engine(&env.state.pool, thread, "pi", 1).await.unwrap();
    nier::db::topics::set_topic_default_engine(&env.state.pool, big, "agy", 1).await.unwrap();
    say(&env, thread, "one").await;
    say(&env, thread, "two").await;
    let from = env.events(thread).await.into_iter().find(|e| e["kind"] == "user_text" && e["body"]["text"] == "two").unwrap();
    let (s, v) = split(&env, big, json!([{"name": "big-two", "range": {"thread_id": thread, "from_event": from["id"]}}]), false).await;
    assert_eq!(s, 200, "{v}");
    let range_thread = nier::db::topics::get_thread(&env.state.pool, v["topics"][0]["thread_id"].as_i64().unwrap()).await.unwrap().unwrap();
    assert_eq!(range_thread.engine, "pi");
    assert_eq!(topic_json(&env, v["topics"][0]["topic_id"].as_i64().unwrap()).await["default_engine"], "agy");
}
