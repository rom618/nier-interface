mod common;
use axum::body::Body;
use axum::http::Request;
use futures_util::StreamExt;
use nier::services::conversation::{self, Append};
use nier::services::ports::WorkerControl;
use serde_json::json;
use tower::ServiceExt;

async fn thread(env: &common::Env, name: &str) -> i64 {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    t["threads"][0]["id"].as_i64().unwrap()
}

fn text(thread_id: i64, kind: &'static str, text: &str, internal: bool, uuid: Option<&str>) -> Append {
    Append { thread_id, kind, role: if kind == "user_text" { "user" } else { "assistant" }, body: json!({"text": text}), internal, source_uuid: uuid.map(String::from), ts: None }
}

#[tokio::test]
async fn paging_hides_internal_and_orders_by_seq() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    for i in 0..5 {
        conversation::append(&env.state, text(t, "user_text", &format!("m{i}"), i == 2, None)).await.unwrap();
    }
    let (s, page) = env.call("GET", &format!("/api/threads/{t}/events"), None).await;
    assert_eq!(s, 200);
    let seqs: Vec<i64> = page.as_array().unwrap().iter().map(|e| e["seq"].as_i64().unwrap()).collect();
    assert_eq!(seqs, vec![1, 2, 4, 5]);
    let (_, page) = env.call("GET", &format!("/api/threads/{t}/events?before_seq=5&limit=2"), None).await;
    let seqs: Vec<i64> = page.as_array().unwrap().iter().map(|e| e["seq"].as_i64().unwrap()).collect();
    assert_eq!(seqs, vec![2, 4]);
    let (s, _) = env.call("GET", "/api/threads/999/events", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn duplicate_source_uuid_is_ignored() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    assert!(conversation::append(&env.state, text(t, "assistant_text", "x", false, Some("u1"))).await.unwrap().is_some());
    assert!(conversation::append(&env.state, text(t, "assistant_text", "x", false, Some("u1"))).await.unwrap().is_none());
    let (_, page) = env.call("GET", &format!("/api/threads/{t}/events"), None).await;
    assert_eq!(page.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn search_finds_visible_text_only_and_survives_odd_input() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    conversation::append(&env.state, text(t, "user_text", "the quick brown fox", false, None)).await.unwrap();
    conversation::append(&env.state, text(t, "user_text", "secret handoff fox", true, None)).await.unwrap();
    let (s, hits) = env.call("GET", "/api/search?q=fox", None).await;
    assert_eq!(s, 200);
    let hits = hits.as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["seq"], 1);
    assert_eq!(hits[0]["thread_id"], t);
    let (s, hits) = env.call("GET", "/api/search?q=%22%20OR%20NEAR(", None).await;
    assert_eq!(s, 200);
    assert!(hits.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn claim_echo_sets_uuid_once() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let ev = conversation::append(&env.state, text(t, "user_text", "hello", false, None)).await.unwrap().unwrap();
    assert_eq!(conversation::claim_echo(&env.state, t, "hello", "u9").await.unwrap(), Some(ev.id));
    assert_eq!(conversation::claim_echo(&env.state, t, "hello", "u10").await.unwrap(), None);
}

#[tokio::test]
async fn a_typed_message_whose_end_was_taken_for_a_paste_is_still_matched_to_its_echo() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let sent = "completed only when done and verified, in_progress when you are working on it";
    let ev = conversation::append(&env.state, text(t, "user_text", sent, false, None)).await.unwrap().unwrap();
    let echo = "completed only when done and verified, in_progress when\n\n<pasted_content id=\"5147\">\n you are working on it\n</pasted_content id=\"5147\">\n";
    let read = nier::engine::claude_code::transcript::unwrap_pasted(echo);
    assert_ne!(read, sent);
    assert_eq!(conversation::claim_echo(&env.state, t, &read, "u1").await.unwrap(), Some(ev.id));
}

#[tokio::test]
async fn an_echo_read_again_is_already_matched_even_when_a_message_with_its_text_is_unclaimed() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let stale = conversation::append(&env.state, text(t, "user_text", "hello", false, None)).await.unwrap().unwrap();
    let stored = conversation::append(&env.state, text(t, "user_text", "hello", false, Some("u1"))).await.unwrap().unwrap();
    assert_eq!(conversation::claim_echo(&env.state, t, "hello", "u1").await.unwrap(), Some(stored.id));
    let open: Option<String> = sqlx::query_scalar("SELECT source_uuid FROM events WHERE id = ?").bind(stale.id).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(open, None);
}

#[tokio::test]
async fn merged_queued_echo_claims_every_message_of_the_run() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let a = conversation::append(&env.state, text(t, "user_text", "a", false, None)).await.unwrap().unwrap();
    let b = conversation::append(&env.state, text(t, "user_text", "b", false, None)).await.unwrap().unwrap();
    assert_eq!(conversation::claim_echo(&env.state, t, "a\nb", "u1").await.unwrap(), Some(a.id));
    let uuids: Vec<Option<String>> = sqlx::query_scalar("SELECT source_uuid FROM events WHERE thread_id = ? AND kind = 'user_text' ORDER BY seq").bind(t).fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(uuids, vec![Some("u1".to_string()), Some("u1#2".to_string())]);
    assert_eq!(b.id, a.id + 1);
    assert_eq!(conversation::claim_echo(&env.state, t, "a\nb", "u2").await.unwrap(), None);
}

#[tokio::test]
async fn a_merged_echo_in_the_agents_order_claims_every_part_whatever_the_send_order() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let a = conversation::append(&env.state, text(t, "user_text", "a", false, None)).await.unwrap().unwrap().id;
    let b = conversation::append(&env.state, text(t, "user_text", "b", false, None)).await.unwrap().unwrap().id;
    assert_eq!(conversation::claim_echo(&env.state, t, "b\na", "u1").await.unwrap(), Some(b));
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND source_uuid IS NULL").bind(t).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(open, 0);
    let uuids: Vec<String> = sqlx::query_scalar("SELECT source_uuid FROM events WHERE id IN (?, ?) ORDER BY id").bind(a).bind(b).fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(uuids, vec!["u1#2".to_string(), "u1".to_string()]);
}

#[tokio::test]
async fn a_joined_echo_of_form_answers_a_message_and_script_results_claims_all_three() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let answers = conversation::append(&env.state, text(t, "results", "My answers in Nier:\n- Item #885: Oui", false, None)).await.unwrap().unwrap().id;
    let typed = conversation::append(&env.state, text(t, "user_text", "tu vas le deposer ou", false, None)).await.unwrap().unwrap().id;
    let scripts = conversation::append(&env.state, text(t, "results", "Scripts the user ran from Nier:\n- Ménage: ran", false, None)).await.unwrap().unwrap().id;
    let echo = "My answers in Nier:\n- Item #885: Oui\ntu vas le deposer ou\n\nScripts the user ran from Nier:\n- Ménage: ran";
    assert_eq!(conversation::claim_echo(&env.state, t, echo, "u1").await.unwrap(), Some(answers));
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE id IN (?, ?, ?) AND source_uuid IS NULL").bind(answers).bind(typed).bind(scripts).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(open, 0);
}

#[tokio::test]
async fn stream_delivers_visible_events_only() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let res = env.app().oneshot(Request::get("/api/stream").header("x-nier-client", common::CLIENT_TOKEN).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.headers()["content-type"], "text/event-stream");
    let mut body = res.into_body().into_data_stream();
    let hello = tokio::time::timeout(std::time::Duration::from_secs(5), body.next()).await.unwrap().unwrap().unwrap();
    let hello = String::from_utf8(hello.to_vec()).unwrap();
    assert!(hello.contains("event: hello") && hello.contains(nier::BUILD_ID) && hello.contains(&format!("\"api\":{}", nier::API_VERSION)), "{hello}");
    conversation::append(&env.state, text(t, "user_text", "hidden", true, None)).await.unwrap();
    conversation::append(&env.state, text(t, "user_text", "shown", false, None)).await.unwrap();
    let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), body.next()).await.unwrap().unwrap().unwrap();
    let chunk = String::from_utf8(chunk.to_vec()).unwrap();
    assert!(chunk.contains("event: event"), "{chunk}");
    assert!(chunk.contains("shown") && !chunk.contains("hidden"), "{chunk}");
}

#[tokio::test]
async fn topic_list_shows_last_line() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    conversation::append(&env.state, text(t, "assistant_text", "last words", false, None)).await.unwrap();
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["last_line"], "last words");
}

#[tokio::test]
async fn search_all_covers_every_topic_but_private_ones_with_topics_and_sessions_first() {
    let env = common::env().await;
    let pool = &env.state.pool;
    let ops = thread(&env, "gitlab-service-accounts").await;
    let other = thread(&env, "billing").await;
    let hidden = thread(&env, "diary").await;
    let old = thread(&env, "old-work").await;
    sqlx::query("UPDATE topics SET goal = 'one gitlab service account per person' WHERE name = 'gitlab-service-accounts'").execute(pool).await.unwrap();
    sqlx::query("UPDATE topics SET private = 1 WHERE name = 'diary'").execute(pool).await.unwrap();
    sqlx::query("UPDATE threads SET archived = 1 WHERE id = ?").bind(old).execute(pool).await.unwrap();
    conversation::append(&env.state, Append { ts: Some(1_000), ..text(other, "user_text", "where are the gitlab service accounts kept", false, None) }).await.unwrap();
    conversation::append(&env.state, Append { ts: Some(2_000), ..text(other, "assistant_text", "the gitlab service accounts live in the vault", false, None) }).await.unwrap();
    conversation::append(&env.state, Append { ts: Some(2_000), ..text(other, "assistant_text", "the gitlab service accounts live in the vault", false, None) }).await.unwrap();
    conversation::append(&env.state, text(hidden, "user_text", "my gitlab service accounts password", false, None)).await.unwrap();
    conversation::append(&env.state, text(old, "user_text", "rotate the gitlab services tokens", false, None)).await.unwrap();
    conversation::append(&env.state, text(other, "user_text", "gitlab service secret", true, None)).await.unwrap();
    sqlx::query("INSERT INTO transcripts (engine, session_id, path, origin, state, topic_id, thread_id, started, scanned, title, first_user) VALUES ('claude-code', 's1', '/a', 'terminal', 'linked', (SELECT topic_id FROM threads WHERE id = ?1), ?1, 5000, 1, 'Gitlab service tokens', '[\"rotate them\"]'), ('claude-code', 's2', '/b', 'terminal', 'linked', (SELECT topic_id FROM threads WHERE id = ?2), ?2, 6000, 1, NULL, '[\"gitlab service of my own\"]'), ('claude-code', 's3', '/c', 'nier', 'linked', (SELECT topic_id FROM threads WHERE id = ?1), ?1, 7000, 1, '<pasted_content id=\"1\">', '[\"<pasted_content>[nier-internal] bootstrap gitlab service\"]')")
        .bind(other)
        .bind(hidden)
        .execute(pool)
        .await
        .unwrap();

    let (s, hits) = env.call("GET", "/api/search/all?q=gitlab%20servic", None).await;
    assert_eq!(s, 200);
    let hits = hits.as_array().unwrap();
    let kinds: Vec<&str> = hits.iter().map(|h| h["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["topic", "session", "message", "message", "message"]);
    assert_eq!(hits[0]["topic_name"], "gitlab-service-accounts");
    assert_eq!(hits[0]["thread_id"], serde_json::Value::Null);
    assert_eq!((hits[1]["topic_name"].as_str(), hits[1]["thread_id"].as_i64(), hits[1]["snippet"].as_str()), (Some("billing"), Some(other), Some("Gitlab service tokens")));
    assert!(hits.iter().all(|h| h["topic_name"] != "diary"));
    let messages: Vec<&serde_json::Value> = hits.iter().filter(|h| h["kind"] == "message").collect();
    assert!(messages.iter().all(|h| h["event_id"].as_i64().is_some() && h["thread_title"].as_str().is_some()));
    assert!(messages.iter().any(|h| h["snippet"].as_str().unwrap().contains("the [gitlab] [service] accounts live")));
    let archived: Vec<&&serde_json::Value> = messages.iter().filter(|h| h["archived"] == true).collect();
    assert_eq!((archived.len(), archived[0]["thread_id"].as_i64()), (1, Some(old)));
    assert!(messages.iter().all(|h| !h["snippet"].as_str().unwrap().contains("secret")));
    let _ = ops;

    let (_, hits) = env.call("GET", "/api/search/all?q=password", None).await;
    assert!(hits.as_array().unwrap().is_empty());
    let (_, hits) = env.call("GET", "/api/search/all?q=g", None).await;
    assert!(hits.as_array().unwrap().is_empty());
    let (s, hits) = env.call("GET", "/api/search/all?q=%22%20OR%20NEAR(%20100%25_", None).await;
    assert_eq!(s, 200);
    assert!(hits.as_array().unwrap().is_empty());
    let (_, hits) = env.call("GET", "/api/search/all?q=gitlab&limit=2", None).await;
    assert_eq!(hits.as_array().unwrap().len(), 2);
}

async fn read_marks(env: &common::Env, thread: i64) -> Vec<(Option<i64>, Option<String>)> {
    let bodies: Vec<String> = sqlx::query_scalar("SELECT body_json FROM events WHERE thread_id = ? AND kind = 'user_text' ORDER BY seq").bind(thread).fetch_all(&env.state.pool).await.unwrap();
    bodies
        .iter()
        .map(|b| {
            let v: serde_json::Value = serde_json::from_str(b).unwrap();
            (v["read_at"].as_i64(), v["read_by"].as_str().map(String::from))
        })
        .collect()
}

#[tokio::test]
async fn a_claimed_echo_marks_the_message_read_and_streams_it() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let mut rx = env.state.bus.subscribe();
    let ev = conversation::append(&env.state, text(t, "user_text", "hello", false, None)).await.unwrap().unwrap();
    assert_eq!(read_marks(&env, t).await, vec![(None, None)]);
    conversation::claim_echo(&env.state, t, "hello", "u1").await.unwrap();
    let marks = read_marks(&env, t).await;
    assert!(marks[0].0.is_some_and(|at| at > 0));
    assert_eq!(marks[0].1.as_deref(), Some("echo"));
    let mut seen = None;
    while let Ok(msg) = rx.try_recv() {
        if let nier::services::stream::StreamMsg::Delivery { event_id, state, .. } = msg {
            seen = Some((event_id, state));
        }
    }
    assert_eq!(seen, Some((ev.id, "read".to_string())));
    conversation::claim_echo(&env.state, t, "hello", "u1").await.unwrap();
    assert_eq!(read_marks(&env, t).await, marks);
}

#[tokio::test]
async fn every_message_of_a_merged_echo_is_read() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    conversation::append(&env.state, text(t, "user_text", "a", false, None)).await.unwrap();
    conversation::append(&env.state, text(t, "user_text", "b", false, None)).await.unwrap();
    conversation::append(&env.state, text(t, "user_text", "c", false, None)).await.unwrap();
    conversation::claim_echo(&env.state, t, "a\nb", "u1").await.unwrap();
    let marks = read_marks(&env, t).await;
    assert!(marks[0].1.is_some() && marks[1].1.is_some());
    assert_eq!(marks[2], (None, None));
}

#[tokio::test]
async fn same_client_id_stores_one_event_and_answers_it_again() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let path = format!("/api/threads/{t}/messages");
    let (s1, first) = env.call("POST", &path, Some(json!({"text": "hello", "client_id": "c1"}))).await;
    assert_eq!(s1, 200);
    let (s2, again) = env.call("POST", &path, Some(json!({"text": "hello", "client_id": "c1"}))).await;
    assert_eq!(s2, 200);
    assert_eq!(first["event_id"], again["event_id"]);
    assert!(first["event_id"].is_i64());
    let (_, other) = env.call("POST", &path, Some(json!({"text": "hello", "client_id": "c2"}))).await;
    assert_ne!(first["event_id"], other["event_id"]);
    let (_, page) = env.call("GET", &format!("/api/threads/{t}/events"), None).await;
    let users = page.as_array().unwrap().iter().filter(|e| e["kind"] == "user_text").count();
    assert_eq!(users, 2);
}

#[tokio::test]
async fn a_joined_echo_of_two_equal_texts_claims_the_oldest_one() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let first_ok = conversation::append(&env.state, text(t, "user_text", "ok", false, None)).await.unwrap().unwrap().id;
    let go = conversation::append(&env.state, text(t, "user_text", "go", false, None)).await.unwrap().unwrap().id;
    let held_ok = conversation::append(&env.state, text(t, "user_text", "ok", false, None)).await.unwrap().unwrap().id;
    assert_eq!(conversation::claim_echo(&env.state, t, "ok\ngo", "u1").await.unwrap(), Some(first_ok));
    let claimed: Vec<Option<String>> = sqlx::query_scalar("SELECT source_uuid FROM events WHERE id IN (?, ?, ?) ORDER BY id").bind(first_ok).bind(go).bind(held_ok).fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(claimed, vec![Some("u1".to_string()), Some("u1#2".to_string()), None]);
}

#[tokio::test]
async fn events_say_who_wrote_them_when_the_app_did() {
    let env = common::env().await;
    let from = thread(&env, "radis").await;
    let to = thread(&env, "beta").await;
    env.state.send_message(to, "my own words").await.unwrap();
    env.state.send_with_context(to, "Answer to question #4: Oui", "Question #4 was: \"Ship it?\"").await.unwrap();
    env.state.send_from_app(to, "from a route card").await.unwrap();
    let target = nier::services::topic_messages::Target { topic: Some("beta"), slot: None, thread: Some(to) };
    nier::services::topic_messages::send(&env.state, from, target, "please look").await.unwrap();
    let (_, page) = env.call("GET", &format!("/api/threads/{to}/events"), None).await;
    let senders: Vec<serde_json::Value> = page.as_array().unwrap().iter().filter(|e| e["kind"] == "user_text").map(|e| e["from_app"].clone()).collect();
    let topic_id: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(from).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(senders, vec![json!(null), json!(null), json!({"kind": "app"}), json!({"kind": "agent", "topic_id": topic_id, "topic": "radis", "thread_id": from, "thread": "radis"})]);
}

#[tokio::test]
async fn a_la_poste_forward_names_its_sender_from_the_original_message() {
    let env = common::env().await;
    let to = thread(&env, "beta").await;
    let topic_id: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(to).fetch_one(&env.state.pool).await.unwrap();
    let kept = env.state.send_from_app(to, &nier::services::laposte::forward_text("deploy is red")).await.unwrap();
    let gone = env.state.send_from_app(to, &nier::services::laposte::forward_text("who am I")).await.unwrap();
    let body = json!({"mid": "m1", "short": "s", "stage": "topic", "from": {"person": "Mathieu", "device": "laptop", "machine": "m", "mine": false}, "body": "deploy is red", "attachments": [], "transfer": false, "replies": []}).to_string();
    sqlx::query("INSERT INTO items (kind, text, short, topic_id, body, created, updated) VALUES ('later', 'x', 'x', ?, ?, 1, 1)").bind(topic_id).bind(body).execute(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO laposte_messages (mid, topic_item_id, forwarded_event_id, created, updated) VALUES ('m1', (SELECT max(id) FROM items), ?, 1, 1)").bind(kept.id).execute(&env.state.pool).await.unwrap();
    let (_, page) = env.call("GET", &format!("/api/threads/{to}/events"), None).await;
    let from = |id: i64| page.as_array().unwrap().iter().find(|e| e["id"] == id).unwrap()["from_app"].clone();
    assert_eq!(from(kept.id), json!({"kind": "laposte", "sender": "Mathieu"}));
    let by_header = env.state.send_from_app(to, &nier::services::laposte::forward_text("again")).await.unwrap();
    sqlx::query("INSERT INTO items (kind, text, short, topic_id, body, created, updated) VALUES ('later', 'x', 'x', ?, ?, 1, 1)").bind(topic_id).bind(json!({"header": "message de David (laptop de David) \u{b7} signature vérifiée"}).to_string()).execute(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO laposte_messages (mid, topic_item_id, forwarded_event_id, created, updated) VALUES ('m2', (SELECT max(id) FROM items), ?, 1, 1)").bind(by_header.id).execute(&env.state.pool).await.unwrap();
    let (_, page) = env.call("GET", &format!("/api/threads/{to}/events"), None).await;
    let from = |id: i64| page.as_array().unwrap().iter().find(|e| e["id"] == id).unwrap()["from_app"].clone();
    assert_eq!(from(by_header.id), json!({"kind": "laposte", "sender": "David"}));
    assert_eq!(from(gone.id), json!({"kind": "laposte", "sender": null}));
}

#[tokio::test]
async fn two_simultaneous_posts_with_one_client_id_store_and_deliver_once() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let path = format!("/api/threads/{t}/messages");
    let body = json!({"text": "hello", "client_id": "race"});
    let ((s1, a), (s2, b)) = tokio::join!(env.call("POST", &path, Some(body.clone())), env.call("POST", &path, Some(body)));
    assert_eq!((s1.as_u16(), s2.as_u16()), (200, 200));
    assert_eq!(a["event_id"], b["event_id"]);
    env.settle(t).await;
    let name = env.engine.names()[0].clone();
    assert_eq!(env.engine.sent(&name).iter().filter(|s| s.as_str() == "hello").count(), 1);
    let users = env.events(t).await.iter().filter(|e| e["kind"] == "user_text").count();
    assert_eq!(users, 1);
    let (_, again) = env.call("POST", &path, Some(json!({"text": "hello", "client_id": "race"}))).await;
    assert_eq!(again["event_id"], a["event_id"]);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(env.engine.sent(&name).iter().filter(|s| s.as_str() == "hello").count(), 1);
}

#[tokio::test]
async fn a_client_id_over_64_characters_is_a_400() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    let path = format!("/api/threads/{t}/messages");
    let (s, _) = env.call("POST", &path, Some(json!({"text": "x", "client_id": "a".repeat(65)}))).await;
    assert_eq!(s.as_u16(), 400);
    let (s, _) = env.call("POST", &path, Some(json!({"text": "x", "client_id": "a".repeat(64)}))).await;
    assert_eq!(s.as_u16(), 200);
}
