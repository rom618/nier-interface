mod common;
use nier::services::disk::check_once;
use nier::services::stream::StreamMsg;

fn drain(rx: &mut tokio::sync::broadcast::Receiver<StreamMsg>) -> Vec<StreamMsg> {
    let mut out = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if matches!(m, StreamMsg::Disk { .. }) {
            out.push(m);
        }
    }
    out
}

#[tokio::test]
async fn disk_watch_flags_full_and_recovers() {
    let env = common::env().await;
    let mut rx = env.state.bus.subscribe();
    check_once(&env.state).await;
    assert!(!env.state.disk.is_full());
    assert!(drain(&mut rx).is_empty());
    env.disk.set_free(0);
    check_once(&env.state).await;
    assert!(env.state.disk.is_full());
    assert!(env.state.disk.status().since.is_some());
    let msgs = drain(&mut rx);
    assert_eq!(msgs.len(), 1);
    assert!(matches!(&msgs[0], StreamMsg::Disk { full: true, low: true, free_bytes: 0, .. }));
    check_once(&env.state).await;
    assert!(drain(&mut rx).is_empty());
    env.disk.set_free(10 << 30);
    check_once(&env.state).await;
    assert!(!env.state.disk.is_full());
    assert!(env.state.disk.status().since.is_none());
    let msgs = drain(&mut rx);
    assert_eq!(msgs.len(), 1);
    assert!(matches!(&msgs[0], StreamMsg::Disk { full: false, low: false, .. }));
}

#[tokio::test]
async fn disk_watch_takes_worst_filesystem() {
    let env = common::env().await;
    let c = &env.state.config;
    std::fs::create_dir_all(&c.scratch_dir).unwrap();
    env.disk.set_path(&c.topics_dir, 1, 50 << 30);
    env.disk.set_path(&c.scratch_dir, 2, 1 << 30);
    check_once(&env.state).await;
    let s = env.state.disk.status();
    assert_eq!(s.free_bytes, 1 << 30);
    assert_eq!(s.path, c.scratch_dir.display().to_string());
    assert!(s.low && !s.full);
}

#[tokio::test]
async fn send_refused_while_disk_full() {
    let env = common::env().await;
    let thread = env.new_thread("full").await;
    let path = format!("/api/threads/{thread}/messages");
    let (status, _) = env.call("POST", &path, Some(serde_json::json!({"text": "boot"}))).await;
    assert_eq!(status, 200);
    env.settle(thread).await;
    let name = env.engine.names().remove(0);
    let before = env.engine.sent(&name).len();
    let rows = |env: &common::Env| {
        let pool = env.state.pool.clone();
        async move { sqlx::query_scalar::<_, i64>("SELECT count(*) FROM events WHERE kind = 'user_text'").fetch_one(&pool).await.unwrap() }
    };
    let stored = rows(&env).await;
    env.disk.set_free(0);
    check_once(&env.state).await;
    let (status, body) = env.call("POST", &path, Some(serde_json::json!({"text": "refused"}))).await;
    assert_eq!(status, 507, "{body}");
    assert!(body["error"].as_str().unwrap().contains("disk full"), "{body}");
    assert_eq!(rows(&env).await, stored);
    assert_eq!(env.engine.sent(&name).len(), before);
    env.disk.set_free(10 << 30);
    check_once(&env.state).await;
    let (status, body) = env.call("POST", &path, Some(serde_json::json!({"text": "again"}))).await;
    assert_eq!(status, 200, "{body}");
    env.settle(thread).await;
    assert!(env.engine.sent(&name).iter().any(|t| t.contains("again")));
}

#[tokio::test]
async fn sqlite_full_is_disk_full_507() {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    let dir = tempfile::tempdir().unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(dir.path().join("t.db")).create_if_missing(true))
        .await
        .unwrap();
    sqlx::query("CREATE TABLE t (b BLOB)").execute(&pool).await.unwrap();
    let pages: i64 = sqlx::query_scalar("PRAGMA page_count").fetch_one(&pool).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("PRAGMA max_page_count = {pages}"))).execute(&pool).await.unwrap();
    let e = sqlx::query("INSERT INTO t VALUES (zeroblob(1000000))").execute(&pool).await.unwrap_err();
    let error = nier::error::ServiceError::from(e);
    assert!(matches!(error, nier::error::ServiceError::DiskFull(_)), "{error:?}");
    assert_eq!(error.status(), axum::http::StatusCode::INSUFFICIENT_STORAGE);
    assert!(error.to_string().contains("disk full"), "{error}");
    sqlx::query(sqlx::AssertSqlSafe(format!("PRAGMA max_page_count = {}", pages + 1000))).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO t VALUES (zeroblob(1000000))").execute(&pool).await.unwrap();
}

#[tokio::test]
async fn sweep_quiet_while_disk_full() {
    let env = common::env_with(|c| {
        c.undelivered_secs = 0;
        c.stuck_secs = 0;
    })
    .await;
    let t = env.new_thread("job").await;
    let path = format!("/api/threads/{t}/messages");
    env.call("POST", &path, Some(serde_json::json!({"text": "boot"}))).await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    env.call("POST", &path, Some(serde_json::json!({"text": "no reply to this"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    sqlx::query("UPDATE events SET source_uuid = NULL WHERE json_extract(body_json, '$.text') = 'no reply to this'").execute(&env.state.pool).await.unwrap();
    env.disk.set_free(0);
    check_once(&env.state).await;
    let report = nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 5000).await;
    assert_eq!((report.undelivered, report.stuck), (0, 0));
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::MessageNotDelivered), 0);
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::WorkerStuck), 0);
    env.disk.set_free(10 << 30);
    check_once(&env.state).await;
    let report = nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 6000).await;
    assert_eq!(report.undelivered, 1);
}

#[tokio::test]
async fn threads_that_were_working_get_one_note_when_space_is_back() {
    let env = common::env().await;
    let busy = env.new_thread("busy").await;
    let idle = env.new_thread("idle").await;
    for t in [busy, idle] {
        env.call("POST", &format!("/api/threads/{t}/messages"), Some(serde_json::json!({"text": "boot"}))).await;
        env.wait_events(t, 2).await;
    }
    env.engine.set_silent(true);
    env.call("POST", &format!("/api/threads/{busy}/messages"), Some(serde_json::json!({"text": "no reply to this"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    env.disk.set_free(0);
    check_once(&env.state).await;
    check_once(&env.state).await;
    env.disk.set_free(10 << 30);
    check_once(&env.state).await;
    check_once(&env.state).await;
    let notes = |t: i64| {
        let pool = env.state.pool.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT body_json FROM events WHERE thread_id = ? AND kind = 'notice'").bind(t).fetch_all(&pool).await.unwrap()
        }
    };
    let busy_notes = notes(busy).await;
    assert_eq!(busy_notes.len(), 1, "{busy_notes:?}");
    assert!(busy_notes[0].contains("Disk was full from") && busy_notes[0].contains("ask it to sum up"));
    assert!(notes(idle).await.is_empty());
}
