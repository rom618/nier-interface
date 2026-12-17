use sqlx::sqlite::SqlitePoolOptions;
use std::borrow::Cow;

#[tokio::test]
async fn agy_rows_whose_echo_collided_are_settled_and_nothing_else_is_touched() {
    let dir = tempfile::tempdir().unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("old.db")).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 41).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('t', 'task', 'active', '/t/1', 1, 1)").execute(&pool).await.unwrap();
    for (id, engine) in [(1, "agy"), (2, "claude-code")] {
        sqlx::query("INSERT INTO threads (id, topic_id, title, state, depth, created, engine, archived) VALUES (?, 1, 'a', 'active', 0, 1, ?, 0)").bind(id).bind(engine).execute(&pool).await.unwrap();
    }
    let failed = r#"{"text":"m","delivery":"failed","error":"not delivered: the agent never read it","repair":"resend","repair_at":5}"#;
    let rows: Vec<(i64, i64, i64, &str, &str, i64, Option<&str>)> = vec![
        (1, 1, 100, "user_text", failed, 0, None),
        (1, 2, 200, "assistant_text", r#"{"text":"a"}"#, 0, Some("u2")),
        (1, 3, 300, "results", r#"{"text":"r"}"#, 0, None),
        (1, 4, 400, "tool_call", r#"{"id":"c"}"#, 0, Some("u4")),
        (1, 5, 500, "user_text", r#"{"text":"last, nobody reacted yet"}"#, 0, None),
        (1, 6, 600, "user_text", r#"{"text":"boot"}"#, 1, None),
        (2, 1, 100, "user_text", r#"{"text":"m"}"#, 0, None),
        (2, 2, 200, "assistant_text", r#"{"text":"a"}"#, 0, Some("x")),
    ];
    for (thread, seq, ts, kind, body, internal, uuid) in rows {
        sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal, source_uuid) VALUES (?, ?, ?, ?, 'user', ?, ?, ?)")
            .bind(thread)
            .bind(seq)
            .bind(ts)
            .bind(kind)
            .bind(body)
            .bind(internal)
            .bind(uuid)
            .execute(&pool)
            .await
            .unwrap();
    }
    full.run(&pool).await.unwrap();
    let got: Vec<(i64, i64, Option<String>, Option<String>, Option<String>, Option<i64>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT thread_id, seq, CASE WHEN source_uuid LIKE 'settled-%' THEN 'settled' ELSE source_uuid END, json_extract(body_json, '$.delivery'), json_extract(body_json, '$.error'), json_extract(body_json, '$.read_at'), json_extract(body_json, '$.read_by'), json_extract(body_json, '$.repair') FROM events ORDER BY thread_id, seq",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let s = |v: &str| Some(v.to_string());
    assert_eq!(
        got,
        vec![
            (1, 1, s("settled"), s("delivered"), None, Some(200), s("echo"), None),
            (1, 2, s("u2"), None, None, None, None, None),
            (1, 3, s("settled"), None, None, None, None, None),
            (1, 4, s("u4"), None, None, None, None, None),
            (1, 5, None, None, None, None, None, None),
            (1, 6, None, None, None, None, None, None),
            (2, 1, None, None, None, None, None, None),
            (2, 2, s("x"), None, None, None, None, None),
        ]
    );
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&pool).await.unwrap();
    assert_eq!(check, "ok");
}
