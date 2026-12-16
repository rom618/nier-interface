use sqlx::sqlite::SqlitePoolOptions;
use std::borrow::Cow;

#[tokio::test]
async fn a_topic_default_is_the_engine_of_its_latest_live_thread() {
    let dir = tempfile::tempdir().unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("old.db")).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 38).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    for (name, folder) in [("mixed", "/t/1"), ("plain", "/t/2"), ("empty", "/t/3"), ("archived", "/t/4")] {
        sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES (?, 'task', 'active', ?, 1, 1)").bind(name).bind(folder).execute(&pool).await.unwrap();
    }
    for (topic, title, engine, created, archived) in [(1, "a", "pi", 1, 0), (1, "b", "agy", 2, 0), (1, "c", "codex", 3, 1), (2, "d", "claude-code", 1, 0), (4, "e", "pi", 1, 1)] {
        sqlx::query("INSERT INTO threads (topic_id, title, state, depth, created, engine, archived) VALUES (?, ?, 'active', 0, ?, ?, ?)")
            .bind(topic)
            .bind(title)
            .bind(created)
            .bind(engine)
            .bind(archived)
            .execute(&pool)
            .await
            .unwrap();
    }
    full.run(&pool).await.unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT name, default_engine FROM topics ORDER BY id").fetch_all(&pool).await.unwrap();
    assert_eq!(
        rows,
        [("mixed", "agy"), ("plain", "claude-code"), ("empty", "claude-code"), ("archived", "claude-code")].map(|(a, b)| (a.to_string(), b.to_string()))
    );
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&pool).await.unwrap();
    assert_eq!(check, "ok");
}
