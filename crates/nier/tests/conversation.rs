mod common;
use axum::body::Body;
use axum::http::Request;
use futures_util::StreamExt;
use nier::services::conversation::{self, Append};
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
async fn reversed_merged_echo_claims_nothing() {
    let env = common::env().await;
    let t = thread(&env, "a").await;
    conversation::append(&env.state, text(t, "user_text", "a", false, None)).await.unwrap();
    conversation::append(&env.state, text(t, "user_text", "b", false, None)).await.unwrap();
    assert_eq!(conversation::claim_echo(&env.state, t, "b\na", "u1").await.unwrap(), None);
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND source_uuid IS NULL").bind(t).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(open, 2);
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
