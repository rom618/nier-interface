use sqlx::sqlite::SqlitePoolOptions;
use std::borrow::Cow;

#[tokio::test]
async fn the_engine_moves_from_the_topic_to_each_of_its_threads() {
    let dir = tempfile::tempdir().unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("old.db")).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 35).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, engine, created, updated) VALUES ('pied', 'task', 'active', '/t/1', 'pi', 1, 1)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('plain', 'task', 'active', '/t/2', 1, 1)").execute(&pool).await.unwrap();
    for (topic, title) in [(1, "a"), (1, "b"), (2, "c")] {
        sqlx::query("INSERT INTO threads (topic_id, title, state, depth, created) VALUES (?, ?, 'active', 0, 1)").bind(topic).bind(title).execute(&pool).await.unwrap();
    }
    full.run(&pool).await.unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT title, engine FROM threads ORDER BY id").fetch_all(&pool).await.unwrap();
    assert_eq!(rows, [("a".to_string(), "pi".to_string()), ("b".to_string(), "pi".to_string()), ("c".to_string(), "claude-code".to_string())]);
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('topics')").fetch_all(&pool).await.unwrap();
    assert!(!columns.contains(&"engine".to_string()), "{columns:?}");
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&pool).await.unwrap();
    assert_eq!(check, "ok");
}
