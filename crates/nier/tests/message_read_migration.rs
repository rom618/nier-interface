use sqlx::sqlite::SqlitePoolOptions;
use std::borrow::Cow;

#[tokio::test]
async fn echoed_messages_are_backfilled_as_read_and_the_others_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("old.db")).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 39).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('t', 'task', 'active', '/t/1', 1, 1)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO threads (topic_id, title, state, depth, created, engine, archived) VALUES (1, 'a', 'active', 0, 1, 'claude-code', 0)").execute(&pool).await.unwrap();
    for (seq, ts, kind, uuid) in [(1, 100, "user_text", Some("u1")), (2, 200, "user_text", None), (3, 300, "assistant_text", Some("u3"))] {
        sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, source_uuid) VALUES (1, ?, ?, ?, 'user', '{\"text\":\"x\"}', ?)")
            .bind(seq)
            .bind(ts)
            .bind(kind)
            .bind(uuid)
            .execute(&pool)
            .await
            .unwrap();
    }
    full.run(&pool).await.unwrap();
    let rows: Vec<(Option<i64>, Option<String>)> =
        sqlx::query_as("SELECT json_extract(body_json, '$.read_at'), json_extract(body_json, '$.read_by') FROM events ORDER BY seq").fetch_all(&pool).await.unwrap();
    assert_eq!(rows, vec![(Some(100), Some("echo".to_string())), (None, None), (None, None)]);
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&pool).await.unwrap();
    assert_eq!(check, "ok");
}
