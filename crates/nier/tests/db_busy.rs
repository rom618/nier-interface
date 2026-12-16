mod common;

use nier::db::{Pool, agent::NewApplied, events, now_ms, sort, topics};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

async fn seed(pool: &Pool, thread: i64, topic: i64, count: i64, ts_offset: i64) {
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?3)
         INSERT INTO events (thread_id, seq, ts, kind, role, body_json) SELECT ?1, i, ?2 + i * 2, 'assistant_text', 'assistant', '{\"text\":\"x\"}' FROM n",
    )
    .bind(thread)
    .bind(ts_offset)
    .bind(count)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO events_fts (rowid, text, thread_id, topic_id) SELECT id, 'word ' || id, thread_id, ? FROM events WHERE thread_id = ? AND id % 50 = 0").bind(topic).bind(thread).execute(pool).await.unwrap();
}

fn writer(pool: Pool, thread: i64, topic: i64, stop: Arc<AtomicBool>) -> tokio::task::JoinHandle<(usize, Vec<String>)> {
    tokio::spawn(async move {
        let (mut ok, mut failed) = (0, Vec::new());
        while !stop.load(Ordering::Relaxed) {
            let e = events::NewEvent { thread_id: thread, topic_id: topic, ts: now_ms(), kind: "assistant_text", role: "assistant", body_json: "{\"text\":\"live\"}", internal: false, source_uuid: None, fts_text: Some("live") };
            match events::append(&pool, &e).await {
                Ok(_) => ok += 1,
                Err(e) => failed.push(e.to_string()),
            }
        }
        (ok, failed)
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_merge_commits_while_live_sessions_keep_writing_events_and_none_of_them_fails() {
    let dir = tempfile::tempdir().unwrap();
    let pool = nier::db::connect(&dir.path().join("nier.db")).await.unwrap();
    let now = now_ms();
    let from = topics::insert_topic(&pool, "brainstorm", "task", "/t/from", "auto", "claude-code", now).await.unwrap();
    let into = topics::insert_topic(&pool, "radis", "task", "/t/into", "auto", "claude-code", now).await.unwrap();
    let live = topics::insert_topic(&pool, "live", "task", "/t/live", "auto", "claude-code", now).await.unwrap();
    let from_thread = topics::insert_thread(&pool, from.id, None, "from", 0, "claude-code", now).await.unwrap().id;
    let into_thread = topics::insert_thread(&pool, into.id, None, "into", 0, "claude-code", now).await.unwrap().id;
    let live_thread = topics::insert_thread(&pool, live.id, None, "live", 0, "claude-code", now).await.unwrap().id;
    seed(&pool, into_thread, into.id, 150_000, 0).await;
    seed(&pool, from_thread, from.id, 2_000, 1).await;

    let stop = Arc::new(AtomicBool::new(false));
    let live_writer = writer(pool.clone(), live_thread, live.id, stop.clone());
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let applied = NewApplied { proposal_id: None, action: "merge", topic_id: Some(from.id), target: Some("radis"), before_json: "{}", after_json: "{}", actor: "test", now };
    let started = std::time::Instant::now();
    let merged = sort::merge_topic(&pool, &sort::MergeWrite { from_topic: from.id, from_threads: &[from_thread], into_thread, into_topic: into.id, applied }).await;
    let took = started.elapsed();
    stop.store(true, Ordering::Relaxed);
    let (appended, failed) = live_writer.await.unwrap();

    assert!(merged.is_ok(), "merge failed after {took:?}: {merged:?}");
    assert!(failed.is_empty(), "{} live append(s) failed during the merge ({took:?}), first: {:?}", failed.len(), failed.first());
    assert!(appended > 0);

    let order: Vec<(i64, i64)> = sqlx::query_as("SELECT seq, ROW_NUMBER() OVER (ORDER BY ts, id) FROM events WHERE thread_id = ? ORDER BY seq").bind(into_thread).fetch_all(&pool).await.unwrap();
    assert_eq!(order.len(), 152_000);
    assert!(order.iter().all(|(seq, n)| seq == n), "seq follows (ts, id) from 1");
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ?").bind(from_thread).fetch_one(&pool).await.unwrap();
    assert_eq!(left, 0);
    let fts_stale: i64 = sqlx::query_scalar("SELECT count(*) FROM events_fts WHERE rowid IN (SELECT id FROM events WHERE thread_id = ?1) AND (thread_id <> ?1 OR topic_id <> ?2)").bind(into_thread).bind(into.id).fetch_one(&pool).await.unwrap();
    assert_eq!(fts_stale, 0);
    let fts_moved: i64 = sqlx::query_scalar("SELECT count(*) FROM events_fts WHERE thread_id = ? AND topic_id = ?").bind(into_thread).bind(into.id).fetch_one(&pool).await.unwrap();
    assert_eq!(fts_moved, 152_000 / 50);
    let live_fts: i64 = sqlx::query_scalar("SELECT count(*) FROM events_fts WHERE thread_id = ? AND topic_id = ?").bind(live_thread).bind(live.id).fetch_one(&pool).await.unwrap();
    assert_eq!(live_fts as usize, appended);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_echo_that_meets_a_locked_database_does_not_show_the_message_twice() {
    let env = common::env().await;
    let thread = env.new_thread("echo").await;
    let (status, _) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(serde_json::json!({"text": "first"}))).await;
    assert_eq!(status, 200);
    env.settle(thread).await;
    let names = env.engine.names();
    assert_eq!(names.len(), 1, "{names:?}");
    let text = "the pc is lagging";
    let sent = nier::services::delivery::append_message(&env.state, thread, text, None, false).await.unwrap();
    events::set_delivery(&env.state.pool, sent.id, "delivered", None).await.unwrap();

    let lock = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&env.state.config.db_path)).await.unwrap();
    let held = lock.begin_with("BEGIN IMMEDIATE").await.unwrap();
    env.engine.push(&names[0], nier::engine::EngineEventKind::UserText { text: text.to_string() });
    tokio::time::sleep(std::time::Duration::from_millis(7_000)).await;
    held.commit().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;

    let shown: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND kind = 'user_text' AND json_extract(body_json, '$.text') = ?").bind(thread).bind(text).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(shown, 1, "the echo became a second message");
}

#[tokio::test]
async fn a_lock_timeout_is_a_503_disk_slow_error() {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nier.db");
    nier::db::connect(&path).await.unwrap().close().await;
    let options = SqliteConnectOptions::new().filename(&path).busy_timeout(std::time::Duration::ZERO);
    let holder = SqlitePoolOptions::new().max_connections(1).connect_with(options.clone()).await.unwrap();
    let mut held = nier::db::begin_write(&holder).await.unwrap();
    sqlx::query("SELECT 1").execute(&mut *held).await.unwrap();
    let waiter = SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
    let busy = nier::db::begin_write(&waiter).await.err().expect("the second writer must hit SQLITE_BUSY");
    let error = nier::error::ServiceError::from(busy);
    assert!(matches!(error, nier::error::ServiceError::DiskSlow), "{error:?}");
    assert_eq!(error.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert!(error.to_string().contains("too slow"), "{error}");
    assert!(error.hint().contains("retry later"), "{}", error.hint());
}

#[tokio::test]
async fn pool_runs_wal_normal() {
    let env = common::env().await;
    let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(synchronous, 1);
}
