mod common;
use nier::services::disk::check_once;
use nier::services::stream::StreamMsg;

async fn recover(env: &common::Env) {
    env.disk.set_free(10 << 30);
    for _ in 0..nier::services::disk::RECOVER_PROBES {
        check_once(&env.state).await;
    }
}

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
    recover(&env).await;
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
async fn the_shared_repos_folder_is_watched() {
    let env = common::env().await;
    let c = &env.state.config;
    std::fs::create_dir_all(&c.repos_dir).unwrap();
    env.disk.set_path(&c.topics_dir, 1, 50 << 30);
    env.disk.set_path(&c.repos_dir, 3, 1 << 30);
    check_once(&env.state).await;
    let s = env.state.disk.status();
    assert_eq!(s.free_bytes, 1 << 30);
    assert_eq!(s.path, c.repos_dir.display().to_string());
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
    recover(&env).await;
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
    assert_eq!((report.undelivered, report.repaired, report.stuck), (0, 0, 0));
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::MessageNotDelivered), 0);
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::WorkerStuck), 0);
    recover(&env).await;
    let report = nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 6000).await;
    assert_eq!(report.undelivered, 0);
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
    recover(&env).await;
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

async fn open_items(env: &common::Env) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM items WHERE state = 'open'").fetch_one(&env.state.pool).await.unwrap()
}

#[tokio::test]
async fn an_agent_question_is_not_answered_while_disk_full() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(serde_json::json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let v =
        serde_json::json!({"verb": "question", "text": "Ship it?", "choices": [{"id": "y", "label": "Yes"}, {"id": "n", "label": "No"}], "allow_other": false});
    let pid = nier::services::pending::open(&env.state, thread, None, "question", &v).await.unwrap();
    env.disk.set_free(0);
    check_once(&env.state).await;
    let path = format!("/api/pending/{pid}/answer");
    let (status, body) = env.call("POST", &path, Some(serde_json::json!({"choice": "y"}))).await;
    assert_eq!(status, 507, "{body}");
    assert!(body["error"].as_str().unwrap().contains("disk full"), "{body}");
    let (_, list) = env.call("GET", "/api/pending", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    assert_eq!(open_items(&env).await, 1);
    recover(&env).await;
    let (status, body) = env.call("POST", &path, Some(serde_json::json!({"choice": "y"}))).await;
    assert_eq!(status, 200, "{body}");
    env.wait_sent("nier-1", 2).await;
    assert!(env.engine.sent("nier-1").iter().any(|t| t.contains("Yes")));
    let (_, list) = env.call("GET", "/api/pending", None).await;
    assert!(list.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_blocking_item_stays_open_while_disk_full() {
    use nier::db::items::NewItem;
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(serde_json::json!({"name": "job", "kind": "task"}))).await;
    let (topic, thread) = (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap());
    let n = NewItem {
        kind: "decision".into(),
        text: "Which db?".into(),
        short: "Which db?".into(),
        topic_id: Some(topic),
        thread_id: Some(thread),
        blocking: true,
        choices_json: Some(serde_json::json!([{"id": "sqlite", "label": "SQLite"}, {"id": "pg", "label": "Postgres"}]).to_string()),
        ..Default::default()
    };
    let id = nier::services::items::create(&env.state, n).await.unwrap().id;
    env.disk.set_free(0);
    check_once(&env.state).await;
    let path = format!("/api/items/{id}/answer");
    let (status, body) = env.call("POST", &path, Some(serde_json::json!({"choice": "pg"}))).await;
    assert_eq!(status, 507, "{body}");
    assert_eq!(open_items(&env).await, 1);
    recover(&env).await;
    let (status, body) = env.call("POST", &path, Some(serde_json::json!({"choice": "pg"}))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["state"], "closed");
}

#[tokio::test]
async fn a_disk_hovering_around_the_threshold_is_one_episode() {
    let env = common::env().await;
    let busy = env.new_thread("busy").await;
    env.call("POST", &format!("/api/threads/{busy}/messages"), Some(serde_json::json!({"text": "boot"}))).await;
    env.wait_events(busy, 2).await;
    env.engine.set_silent(true);
    env.call("POST", &format!("/api/threads/{busy}/messages"), Some(serde_json::json!({"text": "no reply to this"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let mut rx = env.state.bus.subscribe();
    env.disk.set_free(0);
    check_once(&env.state).await;
    for _ in 0..4 {
        env.disk.set_free(10 << 30);
        check_once(&env.state).await;
        check_once(&env.state).await;
        assert!(env.state.disk.is_full());
        env.disk.set_free(0);
        check_once(&env.state).await;
    }
    env.disk.set_free(10 << 30);
    for _ in 0..nier::services::disk::RECOVER_PROBES - 1 {
        check_once(&env.state).await;
        assert!(env.state.disk.is_full());
    }
    let notes = || async {
        sqlx::query_scalar::<_, String>("SELECT body_json FROM events WHERE thread_id = ? AND kind = 'notice'")
            .bind(busy)
            .fetch_all(&env.state.pool)
            .await
            .unwrap()
    };
    assert!(notes().await.is_empty());
    check_once(&env.state).await;
    assert!(!env.state.disk.is_full());
    assert_eq!(notes().await.len(), 1);
    let msgs = drain(&mut rx);
    assert_eq!(msgs.len(), 2, "{msgs:?}");
    assert!(matches!(&msgs[0], StreamMsg::Disk { full: true, .. }));
    assert!(matches!(&msgs[1], StreamMsg::Disk { full: false, .. }));
}

#[tokio::test]
async fn a_message_whose_echo_was_lost_to_the_outage_is_not_reported_forever() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let path = format!("/api/threads/{t}/messages");
    env.call("POST", &path, Some(serde_json::json!({"text": "boot"}))).await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    env.call("POST", &path, Some(serde_json::json!({"text": "sent long before"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    sqlx::query("UPDATE events SET source_uuid = NULL, ts = ts - 3600000 WHERE json_extract(body_json, '$.text') = 'sent long before'")
        .execute(&env.state.pool)
        .await
        .unwrap();
    env.call("POST", &path, Some(serde_json::json!({"text": "sent as the disk filled"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    sqlx::query("UPDATE events SET source_uuid = NULL WHERE json_extract(body_json, '$.text') = 'sent as the disk filled'")
        .execute(&env.state.pool)
        .await
        .unwrap();
    assert_eq!(nier::db::events::missing_echo(&env.state.pool, t, i64::MAX).await.unwrap().len(), 2);
    env.disk.set_free(0);
    check_once(&env.state).await;
    recover(&env).await;
    assert_eq!(nier::db::events::missing_echo(&env.state.pool, t, i64::MAX).await.unwrap().len(), 1);
}

#[tokio::test]
async fn no_worker_is_reported_stuck_at_the_first_sweep_after_the_outage() {
    let env = common::env_with(|c| c.stuck_secs = 60).await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(serde_json::json!({"text": "boot"}))).await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(serde_json::json!({"text": "work on it"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    env.state.workers.get(t).unwrap().status_for_tests().last_growth = nier::db::now_ms() - 600_000;
    env.disk.set_free(0);
    check_once(&env.state).await;
    recover(&env).await;
    let report = nier::services::workers::sweep_once(&env.state, nier::db::now_ms()).await;
    assert_eq!(report.stuck, 0);
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::WorkerStuck), 0);
    let report = nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 61_000).await;
    assert_eq!(report.stuck, 1);
}

#[tokio::test]
async fn a_queued_delivery_refused_for_lack_of_space_fails_without_a_bug_report() {
    use nier::services::delivery::{Job, append_message, enqueue};
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let event = append_message(&env.state, t, "please do it", None, false).await.unwrap();
    env.disk.set_free(0);
    check_once(&env.state).await;
    enqueue(&env.state, t, Job::Message { event_id: event.id, text: "please do it".into(), outbox: None });
    let failed = env.wait_delivery(t, event.id, "failed").await;
    assert!(failed["body"]["error"].as_str().unwrap().contains("disk full"), "{failed}");
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::DeliveryFailed), 0);
}

#[tokio::test]
async fn retry_is_refused_at_once_while_disk_full() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.engine.set_block_start(true);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(serde_json::json!({"text": "please do it"}))).await;
    assert_eq!(s, 200);
    let id = v["event_id"].as_i64().unwrap();
    env.wait_delivery(t, id, "failed").await;
    env.engine.set_block_start(false);
    env.disk.set_free(0);
    check_once(&env.state).await;
    let path = format!("/api/threads/{t}/messages/{id}/retry");
    let (s, v) = env.call("POST", &path, None).await;
    assert_eq!(s, 507, "{v}");
    env.wait_delivery(t, id, "failed").await;
    recover(&env).await;
    let (s, _) = env.call("POST", &path, None).await;
    assert_eq!(s, 200);
    env.wait_delivery(t, id, "delivered").await;
}

#[tokio::test]
async fn the_note_carries_the_start_and_end_of_the_outage() {
    let env = common::env().await;
    let busy = env.new_thread("busy").await;
    env.call("POST", &format!("/api/threads/{busy}/messages"), Some(serde_json::json!({"text": "boot"}))).await;
    env.wait_events(busy, 2).await;
    env.engine.set_silent(true);
    env.call("POST", &format!("/api/threads/{busy}/messages"), Some(serde_json::json!({"text": "no reply to this"}))).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let before = nier::db::now_ms();
    env.disk.set_free(0);
    check_once(&env.state).await;
    recover(&env).await;
    let after = nier::db::now_ms();
    let body: String =
        sqlx::query_scalar("SELECT body_json FROM events WHERE thread_id = ? AND kind = 'notice'").bind(busy).fetch_one(&env.state.pool).await.unwrap();
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    let (from, to) = (body["disk_full"]["from"].as_i64().unwrap(), body["disk_full"]["to"].as_i64().unwrap());
    assert!(before <= from && from <= to && to <= after, "{body}");
    let text = body["text"].as_str().unwrap();
    assert!(text.contains(" UTC") && text.matches('-').count() >= 4, "{text}");
}

struct SlowProbe;

impl nier::services::disk::DiskProbe for SlowProbe {
    fn free_bytes(&self, _: &std::path::Path) -> std::io::Result<(u64, u64)> {
        std::thread::sleep(std::time::Duration::from_millis(300));
        Ok((1, 50 << 30))
    }
}

#[tokio::test]
async fn probing_does_not_block_the_async_runtime() {
    let mut env = common::env().await;
    env.state.disk = std::sync::Arc::new(nier::services::disk::Watch::new(std::sync::Arc::new(SlowProbe)));
    let start = std::time::Instant::now();
    let ticker = async {
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        start.elapsed()
    };
    let (_, woke_after) = tokio::join!(check_once(&env.state), ticker);
    assert!(woke_after < std::time::Duration::from_millis(200), "{woke_after:?}");
}

#[tokio::test]
async fn paths_without_a_filesystem_id_are_all_probed() {
    let env = common::env().await;
    let c = &env.state.config;
    std::fs::create_dir_all(&c.scratch_dir).unwrap();
    env.disk.set_path(&c.topics_dir, 0, 50 << 30);
    env.disk.set_path(&c.scratch_dir, 0, 1 << 30);
    check_once(&env.state).await;
    let s = env.state.disk.status();
    assert_eq!(s.free_bytes, 1 << 30);
    assert_eq!(s.path, c.scratch_dir.display().to_string());
}

#[tokio::test]
async fn refusal_says_space_is_back_while_the_episode_is_held() {
    let env = common::env().await;
    env.disk.set_free(0);
    check_once(&env.state).await;
    env.disk.set_free(10 << 30);
    check_once(&env.state).await;
    assert!(env.state.disk.is_full());
    let error = env.state.disk.ensure_room().unwrap_err();
    assert!(matches!(error, nier::error::ServiceError::DiskFull(_)));
    assert_eq!(error.status(), axum::http::StatusCode::INSUFFICIENT_STORAGE);
    assert!(error.to_string().contains("space is back"), "{error}");
}
