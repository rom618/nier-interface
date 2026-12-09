use sqlx::sqlite::SqlitePoolOptions;
use std::borrow::Cow;

#[tokio::test]
async fn the_chat_migration_keeps_every_topic_and_item_and_allows_the_new_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 19).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated, model, goal, effort) VALUES ('alpha', 'area', 'active', '/t/1', 1, 2, 'opus', 'the goal', 'high')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO threads (topic_id, title, state, depth, created) VALUES (1, 'alpha', 'active', 0, 1)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO items (kind, text, short, topic_id, thread_id, created, updated, result_json) VALUES ('later', 'do it', 'do it', 1, 1, 1, 1, '{}')").execute(&pool).await.unwrap();
    full.run(&pool).await.unwrap();
    let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys").fetch_one(&pool).await.unwrap();
    assert_eq!(fk, 1, "enforcement is back on after the rebuild");
    let (name, kind, goal): (String, String, Option<String>) = sqlx::query_as("SELECT name, kind, goal FROM topics WHERE id = 1").fetch_one(&pool).await.unwrap();
    assert_eq!((name.as_str(), kind.as_str(), goal.as_deref()), ("alpha", "area", Some("the goal")));
    let (effort, model): (Option<String>, Option<String>) = sqlx::query_as("SELECT effort, model FROM threads WHERE topic_id = 1").fetch_one(&pool).await.unwrap();
    assert_eq!((effort.as_deref(), model.as_deref()), (Some("high"), Some("opus")));
    let (text, result): (String, Option<String>) = sqlx::query_as("SELECT text, result_json FROM items WHERE id = 1").fetch_one(&pool).await.unwrap();
    assert_eq!((text.as_str(), result.as_deref()), ("do it", Some("{}")));
    let threads: i64 = sqlx::query_scalar("SELECT count(*) FROM threads WHERE topic_id = 1").fetch_one(&pool).await.unwrap();
    assert_eq!(threads, 1);
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('Chat', 'chat', 'active', '/t/2', 1, 1)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO items (kind, text, short, topic_id, thread_id, created, updated, target_topic_id) VALUES ('route', 'x', 'x', 2, NULL, 1, 1, 1)").execute(&pool).await.unwrap();
    assert!(sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('bad', 'weird', 'active', '/t/3', 1, 1)").execute(&pool).await.is_err());
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&pool).await.unwrap();
    assert_eq!(check, "ok");
    let violations: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check").fetch_all(&pool).await.unwrap();
    assert!(violations.is_empty(), "{violations:?}");
}
