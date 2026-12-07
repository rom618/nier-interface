mod common;
use nier::db::workers as workers_q;
use nier::services::buttons;
use serde_json::{Value, json};

async fn chat(env: &common::Env) -> (i64, i64) {
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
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
async fn get_chat_reads_only_and_the_startup_makes_it() {
    let env = common::env().await;
    let (s, _) = env.call("GET", "/api/chat", None).await;
    assert_eq!(s, 404);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert!(list.as_array().unwrap().is_empty(), "a GET created nothing: {list}");
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (s, v) = env.call("GET", "/api/chat", None).await;
    assert_eq!(s, 200, "{v}");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list.as_array().unwrap().iter().filter(|t| t["kind"] == "chat").count(), 1);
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
    env.new_thread("photos").await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let boot = env.engine.spec(&env.engine.names()[0]).unwrap().bootstrap.unwrap();
    assert!(boot.contains("propose-route") && boot.contains("photos"), "{boot}");
    assert!(!boot.contains("#1 Chat"));
    assert!(boot.contains("do it here with that skill and send no route card") && boot.contains("try the skill first"), "{boot}");
    assert!(boot.contains("cleared after an hour of quiet") && boot.contains("history_search"), "{boot}");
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
    let message = events.iter().find(|e| e["kind"] == "user_text").unwrap();
    assert_eq!(message["body"]["text"], "import the new volumes");
    let worker = env.engine.names().into_iter().find(|n| env.engine.sent(n).iter().any(|t| t.contains("import the new volumes"))).unwrap();
    assert_eq!(env.engine.sent(&worker).last().unwrap(), &nier::engine::from_app("import the new volumes"));
    assert_eq!(events.iter().filter(|e| e["kind"] == "user_text").count(), 1, "the labelled echo is claimed, not shown twice");
}

#[tokio::test]
async fn nothing_reaches_an_existing_topic_before_the_click() {
    let env = common::env().await;
    let target = env.new_thread("photos").await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let photos = topics.as_array().unwrap().iter().find(|t| t["name"] == "photos").unwrap()["id"].as_i64().unwrap();
    let out = press(&env, thread, json!({"topic_id": photos, "text": "add the volume"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(env.events(target).await.is_empty());
    assert_eq!(env.engine.names().len(), 1);
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!(card["choices"][0]["label"], "Send to photos");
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

#[tokio::test]
async fn a_route_card_names_a_similar_topic_and_can_go_there_edited_or_elsewhere() {
    let env = common::env().await;
    let aether_thread = env.new_thread("aether-jekyll").await;
    let photos_thread = env.new_thread("photos").await;
    let (chat_topic, thread) = chat(&env).await;
    warm(&env, thread).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let id_of = |name: &str| topics.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["id"].as_i64().unwrap();
    let (aether, photos) = (id_of("aether-jekyll"), id_of("photos"));

    let out = press(&env, thread, json!({"new_topic": "aether-jekyl", "text": "fix the footer"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!(card["similar"], json!({"topic_id": aether, "name": "aether-jekyll"}));
    let answer = format!("/api/items/{item}/answer");
    let (s, _) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": aether, "text": "  "}))).await;
    assert_eq!(s, 400, "an emptied message is not sent");
    let (s, v) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": aether, "text": "fix the footer, please"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["result"]["created"].as_bool(), v["result"]["name"].as_str()), (Some(false), Some("aether-jekyll")));
    env.wait_events(aether_thread, 2).await;
    assert_eq!(env.events(aether_thread).await.iter().find(|e| e["kind"] == "user_text").unwrap()["body"]["text"], "fix the footer, please");
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert!(topics.as_array().unwrap().iter().all(|t| t["name"] != "aether-jekyl"), "no near-duplicate topic was made");

    let out = press(&env, thread, json!({"new_topic": "garden", "text": "plant the tomatoes"})).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert!(card["similar"].is_null(), "{card}");
    let answer = format!("/api/items/{item}/answer");
    let (s, _) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": chat_topic}))).await;
    assert_eq!(s, 400, "Chat is not a route target");
    let (s, _) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": 9999}))).await;
    assert_eq!(s, 409);
    let (s, v) = env.call("POST", &answer, Some(json!({"choice": "send", "topic_id": photos}))).await;
    assert_eq!((s.as_u16(), v["result"]["name"].as_str()), (200, Some("photos")), "{v}");
    env.wait_events(photos_thread, 2).await;
    assert_eq!(env.events(photos_thread).await.iter().find(|e| e["kind"] == "user_text").unwrap()["body"]["text"], "plant the tomatoes");
}

#[tokio::test]
async fn a_proposed_topic_names_a_similar_active_topic() {
    let env = common::env().await;
    let thread = env.new_thread("homeserver").await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let homeserver = topics[0]["id"].as_i64().unwrap();
    nier::services::topics::set_info(&env.state, homeserver, nier::services::topics::InfoPatch { goal: Some("nightly restic backup of the server".into()), ..Default::default() }).await.unwrap();
    warm(&env, thread).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let out = buttons::press(&env.state, &worker, "propose-topic", "The restic backup deserves its own topic", Some(json!({"name": "restic-nightly"}))).await.unwrap();
    let item = out["item_id"].as_i64().unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == item).unwrap();
    assert_eq!(card["similar"], json!({"topic_id": homeserver, "name": "homeserver"}));
    let out = buttons::press(&env.state, &worker, "propose-topic", "A place for the garden", Some(json!({"name": "garden"}))).await.unwrap();
    let card = items(&env).await.into_iter().find(|i| i["id"] == out["item_id"]).unwrap();
    assert!(card["similar"].is_null(), "{card}");
}

#[tokio::test]
async fn a_route_card_is_the_same_only_with_the_same_message_and_target() {
    let env = common::env().await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    let a = press(&env, thread, json!({"new_topic": "garden", "text": "plant the tomatoes"})).await.unwrap()["item_id"].as_i64().unwrap();
    let again = press(&env, thread, json!({"new_topic": "garden", "text": "Plant  the tomatoes "})).await.unwrap();
    assert_eq!((again["item_id"].as_i64(), again["existing"].as_bool()), (Some(a), Some(true)));
    let other_text = press(&env, thread, json!({"new_topic": "garden", "text": "water the roses"})).await.unwrap()["item_id"].as_i64().unwrap();
    let other_target = press(&env, thread, json!({"new_topic": "orchard", "text": "plant the tomatoes"})).await.unwrap()["item_id"].as_i64().unwrap();
    assert!(other_text != a && other_target != a && other_text != other_target);
}

const HOUR_MS: i64 = 3_600_000;

async fn quiet_chat() -> (common::Env, i64) {
    let env = common::env_with(|c| c.idle_swap_secs = 1_000_000).await;
    let (_, thread) = chat(&env).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "remember the zebrafish"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    (env, thread)
}

fn clears(events: &[Value]) -> Vec<Value> {
    events.iter().filter(|e| e["kind"] == "marker" && e["body"]["kind"] == "clear").cloned().collect()
}

#[tokio::test]
async fn uc_chat_clear_1_a_quiet_hour_clears_once_and_stops_the_worker() {
    let (env, thread) = quiet_chat().await;
    assert_eq!(env.state.workers.len(), 1);
    let now = nier::db::now_ms() + 2 * HOUR_MS;
    nier::services::workers::sweep_once(&env.state, now).await;
    let marks = clears(&env.events(thread).await);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0]["body"]["text"], "Context cleared after an hour of quiet");
    assert_eq!(env.state.workers.len(), 0);
    nier::services::workers::sweep_once(&env.state, now + HOUR_MS).await;
    assert_eq!(clears(&env.events(thread).await).len(), 1);
}

#[tokio::test]
async fn uc_chat_clear_1b_a_new_message_after_the_clear_starts_a_new_quiet_period() {
    let (env, thread) = quiet_chat().await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "back again"}))).await;
    env.settle(thread).await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 10 * 60_000).await;
    assert_eq!(clears(&env.events(thread).await).len(), 1);
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    assert_eq!(clears(&env.events(thread).await).len(), 2);
}

#[tokio::test]
async fn uc_chat_clear_1c_zero_turns_it_off() {
    let env = common::env_with(|c| {
        c.idle_swap_secs = 1_000_000;
        c.chat_idle_clear_secs = 0;
    })
    .await;
    let (_, thread) = chat(&env).await;
    warm(&env, thread).await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 100 * HOUR_MS).await;
    assert!(clears(&env.events(thread).await).is_empty());
}

#[tokio::test]
async fn uc_chat_clear_2_ten_quiet_minutes_clear_nothing() {
    let (env, thread) = quiet_chat().await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 10 * 60_000).await;
    assert!(clears(&env.events(thread).await).is_empty());
    assert_eq!(env.state.workers.len(), 1);
}

#[tokio::test]
async fn uc_chat_clear_3_a_normal_topic_is_never_cleared_by_quiet() {
    let env = common::env_with(|c| c.idle_swap_secs = 1_000_000).await;
    let t = env.new_thread("job").await;
    warm(&env, t).await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    assert!(clears(&env.events(t).await).is_empty());
    assert_eq!(env.state.workers.len(), 1);
}

#[tokio::test]
async fn uc_chat_clear_4_an_open_pending_item_blocks_the_clear() {
    let (env, thread) = quiet_chat().await;
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 1)").bind(thread).execute(&env.state.pool).await.unwrap();
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    assert!(clears(&env.events(thread).await).is_empty());
    assert_eq!(env.state.workers.len(), 1);
}

#[tokio::test]
async fn uc_chat_clear_5_events_before_the_marker_stay_in_the_page_and_in_search() {
    let (env, thread) = quiet_chat().await;
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 2 * HOUR_MS).await;
    let events = env.events(thread).await;
    assert!(events.iter().any(|e| e["kind"] == "user_text" && e["body"]["text"] == "remember the zebrafish"), "{events:?}");
    assert_eq!(clears(&events).len(), 1);
    let (s, hits) = env.call("GET", "/api/search?q=zebrafish", None).await;
    assert_eq!(s, 200);
    assert!(!hits.as_array().unwrap().is_empty(), "{hits}");
}
