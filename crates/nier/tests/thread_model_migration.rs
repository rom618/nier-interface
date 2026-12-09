use sqlx::sqlite::SqlitePoolOptions;
use std::borrow::Cow;

#[tokio::test]
async fn the_topic_model_and_effort_move_to_its_claude_threads_only() {
    let dir = tempfile::tempdir().unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("old.db")).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 34).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, model, effort, created, updated) VALUES ('tuned', 'task', 'active', '/t/1', 'sonnet', 'high', 1, 1)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('plain', 'task', 'active', '/t/2', 1, 1)").execute(&pool).await.unwrap();
    for (topic, title, engine) in [(1, "a", "claude-code"), (1, "b", "pi"), (2, "c", "claude-code")] {
        sqlx::query("INSERT INTO threads (topic_id, title, state, depth, created, engine) VALUES (?, ?, 'active', 0, 1, ?)").bind(topic).bind(title).bind(engine).execute(&pool).await.unwrap();
    }
    full.run(&pool).await.unwrap();
    let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as("SELECT title, model, effort FROM threads ORDER BY id").fetch_all(&pool).await.unwrap();
    assert_eq!(rows, [("a".to_string(), Some("sonnet".to_string()), Some("high".to_string())), ("b".to_string(), None, None), ("c".to_string(), None, None)]);
    let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('topics')").fetch_all(&pool).await.unwrap();
    assert!(!columns.contains(&"model".to_string()) && !columns.contains(&"effort".to_string()), "{columns:?}");
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&pool).await.unwrap();
    assert_eq!(check, "ok");
}
