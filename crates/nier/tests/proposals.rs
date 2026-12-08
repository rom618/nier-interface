mod common;
use nier::db::workers as workers_q;
use nier::services::buttons;
use serde_json::{Value, json};

async fn topic(env: &common::Env, name: &str, kind: &str) -> (i64, i64) {
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": kind}))).await;
    assert_eq!(s, 200, "{t}");
    (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

async fn warm(env: &common::Env, thread: i64) {
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
}

async fn propose(env: &common::Env, thread: i64, verb: &str, data: Value) -> i64 {
    warm(env, thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let out = buttons::press(&env.state, &worker, verb, "because", Some(data)).await.unwrap();
    out["item_id"].as_i64().unwrap()
}

async fn accept(env: &common::Env, item: i64) -> (u16, Value) {
    let (s, v) = env.call("POST", &format!("/api/items/{item}/answer"), Some(json!({"choice": "accept"}))).await;
    (s.as_u16(), v)
}

async fn names(env: &common::Env) -> Vec<String> {
    let (_, list) = env.call("GET", "/api/topics", None).await;
    list.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

async fn topic_state(env: &common::Env, name: &str) -> String {
    let (_, list) = env.call("GET", "/api/topics", None).await;
    list.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["state"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn accepting_a_split_creates_the_parts() {
    let env = common::env().await;
    let (_, thread) = topic(&env, "big", "task").await;
    let item = propose(&env, thread, "propose-split", json!({"parts": [{"name": "part-a", "goal": "first half"}, "part-b"]})).await;
    let (s, v) = accept(&env, item).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["state"], "closed");
    assert!(v["closed"]["line"].as_str().unwrap().starts_with("applied: created the topics part-a, part-b"), "{v}");
    assert_eq!((v["result"]["created"].as_bool(), v["result"]["name"].as_str()), (Some(true), Some("part-a")));
    let ns = names(&env).await;
    assert!(ns.contains(&"part-a".to_string()) && ns.contains(&"part-b".to_string()));
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let a = list.as_array().unwrap().iter().find(|t| t["name"] == "part-a").unwrap();
    assert_eq!(a["goal"], "first half");
    assert_eq!(v["result"]["topic_id"], a["id"]);
}

#[tokio::test]
async fn accepting_a_thread_on_a_task_topic_makes_it_an_area_with_the_thread() {
    let env = common::env().await;
    let (topic_id, thread) = topic(&env, "web", "task").await;
    let item = propose(&env, thread, "propose-thread", json!({"title": "frontend"})).await;
    let (s, v) = env.call("GET", &format!("/api/items/{item}/preview"), None).await;
    assert_eq!(s, 200);
    assert!(v["summary"].as_str().unwrap().contains("makes web an area"), "{v}");
    let (s, v) = accept(&env, item).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["result"]["created"], true);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let web = list.as_array().unwrap().iter().find(|t| t["id"] == topic_id).unwrap();
    assert_eq!(web["kind"], "area");
    let titles: Vec<&str> = web["threads"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["web", "frontend"]);
    assert_eq!(v["result"]["thread_id"], web["threads"][1]["id"]);
}

#[tokio::test]
async fn accepting_a_merge_applies_and_undo_restores() {
    let env = common::env().await;
    let (_, thread) = topic(&env, "scrap", "task").await;
    topic(&env, "keeper", "task").await;
    let item = propose(&env, thread, "propose-merge", json!({"into": "keeper"})).await;
    nier::services::workers::retire_thread(&env.state, thread).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let (s, v) = accept(&env, item).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["closed"]["line"].as_str().unwrap().contains("merged scrap into keeper"));
    assert_eq!(topic_state(&env, "scrap").await, "archived");
    let (_, applied) = env.call("GET", "/api/sort/applied", None).await;
    let id = applied[0]["id"].as_i64().unwrap();
    assert_eq!(applied[0]["action"], "merge_into");
    let (s, u) = env.call("POST", &format!("/api/sort/applied/{id}/undo"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{u}");
    assert_eq!(topic_state(&env, "scrap").await, "active");
}

#[tokio::test]
async fn preview_writes_nothing() {
    let env = common::env().await;
    let (_, thread) = topic(&env, "big", "task").await;
    let item = propose(&env, thread, "propose-split", json!({"parts": ["p1", "p2"]})).await;
    let before = names(&env).await;
    let (s, v) = env.call("GET", &format!("/api/items/{item}/preview"), None).await;
    assert_eq!(s, 200);
    assert_eq!(v["summary"], "creates 2 topics: p1, p2");
    assert_eq!(names(&env).await, before);
    let (_, items) = env.call("GET", "/api/items", None).await;
    assert_eq!(items.as_array().unwrap().iter().find(|i| i["id"] == item).unwrap()["state"], "open");
    let (s, _) = env.call("GET", "/api/items/9999/preview", None).await;
    assert_eq!(s, 404);
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let todo = buttons::press(&env.state, &worker, "todo-for-you", "look at it", None).await.unwrap();
    let (s, _) = env.call("GET", &format!("/api/items/{}/preview", todo["item_id"]), None).await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn a_failed_apply_leaves_the_item_open_and_says_why() {
    let env = common::env().await;
    let (_, thread) = topic(&env, "src", "task").await;
    topic(&env, "taken", "task").await;
    let item = propose(&env, thread, "propose-topic", json!({"name": "taken"})).await;
    let (s, v) = accept(&env, item).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("taken"));
    let (_, items) = env.call("GET", "/api/items", None).await;
    assert_eq!(items.as_array().unwrap().iter().find(|i| i["id"] == item).unwrap()["state"], "open");
}

#[tokio::test]
async fn accepting_a_new_topic_proposal_creates_it_with_its_goal() {
    let env = common::env().await;
    let (_, thread) = topic(&env, "src", "task").await;
    let item = propose(&env, thread, "propose-topic", json!({"name": "fresh", "kind": "area", "goal": "a new place"})).await;
    let (s, v) = accept(&env, item).await;
    assert_eq!(s, 200, "{v}");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let t = list.as_array().unwrap().iter().find(|t| t["name"] == "fresh").unwrap();
    assert_eq!((t["kind"].as_str(), t["goal"].as_str()), (Some("area"), Some("a new place")));
    assert_eq!(v["result"]["topic_id"], t["id"]);
}

#[tokio::test]
async fn an_older_proposal_without_a_verb_is_still_just_selected() {
    let env = common::env().await;
    let (topic_id, thread) = topic(&env, "src", "task").await;
    let item = nier::services::items::create(
        &env.state,
        nier::db::items::NewItem { kind: "proposal".into(), text: "old".into(), short: "old".into(), topic_id: Some(topic_id), thread_id: Some(thread), choices_json: Some(json!([{"id": "accept", "label": "Accept"}]).to_string()), body: Some("{\"name\":\"x\"}".into()), ..Default::default() },
    )
    .await
    .unwrap();
    let (s, v) = accept(&env, item.id).await;
    assert_eq!((s, v["state"].as_str()), (200, Some("selected")));
}

async fn area_with_two_threads(env: &common::Env) -> (i64, i64, i64) {
    let (area, first) = topic(env, "area", "area").await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "second", "kind": "area", "parent_topic": area}))).await;
    assert_eq!(s, 200, "{t}");
    let second = t["threads"][1]["id"].as_i64().unwrap();
    (area, first, second)
}

#[tokio::test]
async fn move_thread_dry_run_then_apply_then_undo() {
    let env = common::env().await;
    let (area, first, second) = area_with_two_threads(&env).await;
    let (other, _) = topic(&env, "other", "task").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{second}/move"), Some(json!({"topic_id": other}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["dry_run"].as_bool(), v["changed"].as_bool(), v["action"].as_str()), (Some(true), Some(true), Some("move_thread")));
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let n_threads = |list: &Value, id: i64| list.as_array().unwrap().iter().find(|t| t["id"] == id).unwrap()["threads"].as_array().unwrap().len();
    assert_eq!((n_threads(&list, area), n_threads(&list, other)), (2, 1));
    let (s, v) = env.call("POST", &format!("/api/threads/{second}/move"), Some(json!({"topic_id": other, "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let applied_id = v["id"].as_i64().unwrap();
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!((n_threads(&list, area), n_threads(&list, other)), (1, 2));
    let (s, u) = env.call("POST", &format!("/api/sort/applied/{applied_id}/undo"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{u}");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!((n_threads(&list, area), n_threads(&list, other)), (2, 1));
    let _ = first;
}

#[tokio::test]
async fn moving_the_only_thread_is_refused() {
    let env = common::env().await;
    let (_, thread) = topic(&env, "solo", "task").await;
    let (other, _) = topic(&env, "other", "task").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/move"), Some(json!({"topic_id": other, "dry_run": false}))).await;
    assert_eq!(s, 409);
    assert_eq!(v["error"], "move the topic instead (merge)");
    let (s, _) = env.call("POST", "/api/threads/999/move", Some(json!({"topic_id": other}))).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_working_thread_is_not_moved() {
    let env = common::env().await;
    let (_, _, second) = area_with_two_threads(&env).await;
    let (other, _) = topic(&env, "other", "task").await;
    warm(&env, second).await;
    let name = env.engine.names()[0].clone();
    env.engine.push(&name, nier::engine::EngineEventKind::ToolCall { id: "t".into(), name: "Bash".into(), input: json!({}) });
    env.wait_events(second, 3).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{second}/move"), Some(json!({"topic_id": other, "dry_run": false}))).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn accepting_a_move_proposal_moves_the_thread_and_carries_its_context() {
    let env = common::env().await;
    let (area, _, second) = area_with_two_threads(&env).await;
    let (other, _) = topic(&env, "other", "task").await;
    let item = propose(&env, second, "propose-move", json!({"to": "other"})).await;
    env.engine.push(&env.engine.names()[0], nier::engine::EngineEventKind::TurnEnd);
    let (s, v) = accept(&env, item).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["result"]["topic_id"], other);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let area_v = list.as_array().unwrap().iter().find(|t| t["id"] == area).unwrap();
    assert_eq!(area_v["threads"].as_array().unwrap().len(), 1);
    let folder = env.topic_folder("other").await;
    let own = nier::services::bootstrap::thread_handoff_dir(&folder, second);
    assert_eq!(std::fs::read_dir(&own).map(|d| d.count()).unwrap_or(0), 1, "the thread's own handoff dir follows it");
    assert!(!nier::services::bootstrap::thread_handoff_dir(&env.topic_folder("area").await, second).exists());
}

#[tokio::test]
async fn a_proposal_with_a_slot_puts_the_topic_in_that_slot() {
    let env = common::env().await;
    let (_, thread) = topic(&env, "src", "task").await;
    let item = propose(&env, thread, "propose-topic", json!({"name": "paper", "slot": 7})).await;
    let (_, p) = env.call("GET", &format!("/api/items/{item}/preview"), None).await;
    assert!(p.to_string().contains("slot 7"), "{p}");
    let (s, v) = accept(&env, item).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["result"]["summary"].as_str().unwrap().contains("in slot 7"), "{v}");
    let target = v["result"]["topic_id"].as_i64().unwrap();
    let (_, slots) = env.call("GET", "/api/slots", None).await;
    assert_eq!(slots["slots"][6].as_i64(), Some(target), "{slots}");
    let placed = slots["slots"].as_array().unwrap().iter().filter(|t| t.as_i64() == Some(target)).count();
    assert_eq!(placed, 1);
}

async fn kind_of(env: &common::Env, name: &str) -> String {
    let (_, list) = env.call("GET", "/api/topics", None).await;
    list.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["kind"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_kind_proposal_from_another_topic_names_its_target_and_applies_only_on_accept() {
    let env = common::env().await;
    let (radis, _) = topic(&env, "radis", "task").await;
    let (here, thread) = topic(&env, "nier", "task").await;
    let item = propose(&env, thread, "propose-kind", json!({"kind": "area", "topic": "radis"})).await;
    let (_, items) = env.call("GET", &format!("/api/items?topic={here}"), None).await;
    let card = items.as_array().unwrap().iter().find(|i| i["id"] == item).unwrap();
    assert_eq!(card["name"], "radis", "{card}");
    assert_eq!(kind_of(&env, "radis").await, "task");
    let (s, v) = env.call("GET", &format!("/api/items/{item}/preview"), None).await;
    assert_eq!(s, 200);
    assert_eq!(v["summary"], "sets the kind of radis to area");
    assert_eq!(kind_of(&env, "radis").await, "task");
    let (s, v) = accept(&env, item).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["result"]["topic_id"], radis);
    assert_eq!(kind_of(&env, "radis").await, "area");
    assert_eq!(kind_of(&env, "nier").await, "task");
    let by_id = propose(&env, thread, "propose-kind", json!({"kind": "task", "topic": radis})).await;
    assert_ne!(by_id, item);
    let own = propose(&env, thread, "propose-kind", json!({"kind": "area"})).await;
    let (_, items) = env.call("GET", &format!("/api/items?topic={here}"), None).await;
    assert_eq!(items.as_array().unwrap().iter().find(|i| i["id"] == own).unwrap()["name"], "nier");
    assert_eq!(accept(&env, own).await.0, 200);
    assert_eq!(kind_of(&env, "nier").await, "area");
}

#[tokio::test]
async fn a_kind_proposal_for_an_unknown_topic_is_refused_at_the_button() {
    let env = common::env().await;
    let (_, thread) = topic(&env, "nier", "task").await;
    warm(&env, thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let err = buttons::press(&env.state, &worker, "propose-kind", "make it an area", Some(json!({"kind": "area", "topic": "nowhere"}))).await.unwrap_err();
    assert!(err.to_string().contains("data.topic nowhere is not a topic"), "{err}");
    let err = buttons::press(&env.state, &worker, "propose-kind", "make it an area", Some(json!({"kind": "area", "topic": true}))).await.unwrap_err();
    assert!(matches!(err, nier::error::ServiceError::BadRequest(_)));
}
