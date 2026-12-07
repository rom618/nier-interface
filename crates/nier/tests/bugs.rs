mod common;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use futures_util::StreamExt;
use nier::db::bugs as bugs_q;
use nier::engine::{Engine, WorkerSpec};
use nier::services::bugs::{self, BugKind, BugSink, SentrySink};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

#[tokio::test]
async fn repeats_are_counted_but_sent_once_per_window() {
    let env = common::env().await;
    for _ in 0..3 {
        bugs::report(&env.state, BugKind::WorkerDied, None, "x").await;
    }
    bugs::report(&env.state, BugKind::TranscriptUnknownType, Some("a"), "x").await;
    bugs::report(&env.state, BugKind::TranscriptUnknownType, Some("b"), "x").await;
    assert_eq!(env.sink.count_of(BugKind::WorkerDied), 1);
    assert_eq!(env.sink.count_of(BugKind::TranscriptUnknownType), 2);
    assert_eq!(bugs_q::count_of(&env.state.pool, "nier:WorkerDied").await.unwrap(), 3);
    assert_eq!(bugs_q::count_of(&env.state.pool, "nier:TranscriptUnknownType:a").await.unwrap(), 1);
}

#[tokio::test]
async fn zero_window_sends_every_repeat() {
    let env = common::env_with(|c| c.bug_repeat_secs = 0).await;
    for _ in 0..3 {
        bugs::report(&env.state, BugKind::WorkerDied, None, "x").await;
    }
    assert_eq!(env.sink.count_of(BugKind::WorkerDied), 3);
    assert_eq!(env.sink.reports.lock().unwrap()[2].count, 3);
}

#[tokio::test]
async fn sentry_sink_posts_an_envelope_with_the_fingerprint_to_a_fake_ciel() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    let app = Router::new().route(
        "/api/1/envelope/",
        axum::routing::post(move |body: axum::body::Bytes| {
            let seen = seen2.clone();
            async move {
                seen.lock().unwrap().push(String::from_utf8_lossy(&body).into_owned());
                axum::Json(json!({"id": "x"}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let sink = Arc::new(SentrySink::new(&format!("http://publickey@127.0.0.1:{port}/1")).unwrap());
    let report = bugs::BugReport { kind: BugKind::WorkerDied, fingerprint: BugKind::WorkerDied.fingerprint(None), message: "worker 3 is gone".into(), count: 1, context: bugs::BugContext::default().with("thread_id", 100).with("tmux", "nier-3").with("cause", "tmux session is gone") };
    sink.report(&report);
    let s2 = sink.clone();
    let flushed = tokio::task::spawn_blocking(move || s2.flush(Duration::from_secs(10))).await.unwrap();
    assert!(flushed);
    for _ in 0..100 {
        if !seen.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let bodies = seen.lock().unwrap().clone();
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].contains("nier:WorkerDied") && bodies[0].contains("WorkerDied: worker 3 is gone"), "{}", bodies[0]);
    assert!(bodies[0].contains("\"tmux\":\"nier-3\"") && bodies[0].contains("\"thread_id\":\"100\"") && bodies[0].contains("\"cause\":\"tmux session is gone\""), "{}", bodies[0]);
}

#[tokio::test]
async fn second_worker_for_a_thread_is_refused_and_reported() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (50, ?, 'fake', 'nier-50', 'h', 'warm', 1, 1)").bind(t).execute(&env.state.pool).await.unwrap();
    let spec = WorkerSpec { effort: None, name: "nier-50".into(), cwd: env.dir.path().into(), model: "m".into(), perm_mode: "auto".into(), env: vec![], settings_dir: env.dir.path().join("w"), bootstrap: None, extra_dirs: vec![], allow_rules: vec![], resume: None, ephemeral: false };
    env.engine.start(spec).await.unwrap();
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(s, 200);
    let failed = env.wait_delivery(t, v["event_id"].as_i64().unwrap(), "failed").await;
    assert!(failed["body"]["error"].as_str().unwrap().contains("not tracked") || failed["body"]["error"].as_str().unwrap().contains("already"), "{failed}");
    assert_eq!(env.sink.count_of(BugKind::TwoWorkersOneThread), 1);
    let first = nier::db::workers::insert(&env.state.pool, t, "fake", "h2", 1).await.unwrap();
    assert!(matches!(first, nier::db::workers::InsertOutcome::LiveWorkerExists));
}

#[tokio::test]
async fn stale_handoff_is_reported_and_still_used() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let hd = nier::services::bootstrap::thread_handoff_dir(&env.topic_folder("job").await, t);
    std::fs::create_dir_all(&hd).unwrap();
    let file = std::fs::File::create(hd.join("old.md")).unwrap();
    std::io::Write::write_all(&mut &file, b"OLD HANDOFF").unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
    for i in 0..25 {
        nier::services::conversation::append(&env.state, nier::services::conversation::Append { thread_id: t, kind: "user_text", role: "user", body: json!({"text": format!("newer than handoff {i}")}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    }
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(s, 200);
    env.settle(t).await;
    assert_eq!(env.sink.count_of(BugKind::HandoffStale), 1);
    assert!(env.engine.sent("nier-1")[0].contains("OLD HANDOFF"));
}

#[tokio::test]
async fn stale_handoff_with_all_newer_messages_in_the_tail_is_not_reported() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let hd = nier::services::bootstrap::thread_handoff_dir(&env.topic_folder("job").await, t);
    std::fs::create_dir_all(&hd).unwrap();
    let file = std::fs::File::create(hd.join("old.md")).unwrap();
    std::io::Write::write_all(&mut &file, b"OLD HANDOFF").unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
    for i in 0..3 {
        nier::services::conversation::append(&env.state, nier::services::conversation::Append { thread_id: t, kind: "user_text", role: "user", body: json!({"text": format!("newer than handoff {i}")}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    }
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(s, 200);
    env.settle(t).await;
    assert_eq!(env.sink.count_of(BugKind::HandoffStale), 0);
    assert!(env.engine.sent("nier-1")[0].contains("OLD HANDOFF"));
}

#[tokio::test]
async fn lagging_stream_client_is_reported() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let res = env.app().oneshot(Request::get("/api/stream").header("x-nier-client", common::CLIENT_TOKEN).body(Body::empty()).unwrap()).await.unwrap();
    let mut body = res.into_body().into_data_stream();
    for _ in 0..1200 {
        env.state.bus.send(nier::services::stream::StreamMsg::Worker { thread_id: t, state: "warm".into() });
    }
    let mut saw_lag = false;
    for _ in 0..3 {
        let chunk = tokio::time::timeout(Duration::from_secs(5), body.next()).await.unwrap().unwrap().unwrap();
        if String::from_utf8_lossy(&chunk).contains("event: lagged") {
            saw_lag = true;
            break;
        }
    }
    assert!(saw_lag);
    assert_eq!(env.sink.count_of(BugKind::StreamStalled), 1);
}

#[tokio::test]
async fn failed_message_write_is_reported() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "first"}))).await;
    assert_eq!(s, 200);
    env.wait_events(t, 2).await;
    sqlx::query("DROP TABLE events_fts").execute(&env.state.pool).await.unwrap();
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "second"}))).await;
    assert_eq!(s, 500);
    assert_eq!(env.sink.count_of(BugKind::DbWriteFailed), 1);
}

#[tokio::test]
async fn blocked_start_reports_bug_and_marks_worker_dead() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.engine.set_block_start(true);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(s, 200);
    let failed = env.wait_delivery(t, v["event_id"].as_i64().unwrap(), "failed").await;
    assert!(failed["body"]["error"].as_str().unwrap().contains("worker did not start"), "{failed}");
    assert_eq!(env.sink.count_of(BugKind::WorkerStartBlocked), 1);
    let state: String = sqlx::query_scalar("SELECT state FROM workers WHERE thread_id = ?").bind(t).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(state, "dead");
    assert!(env.state.workers.is_empty());
}
