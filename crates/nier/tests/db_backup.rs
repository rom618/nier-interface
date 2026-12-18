use sqlx::sqlite::SqlitePoolOptions;
use std::borrow::Cow;

fn backups(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("old.db.before-")).collect();
    names.sort();
    names
}

#[tokio::test]
async fn pending_migrations_copy_the_database_first_and_only_then() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let last = full.iter().map(|m| m.version).max().unwrap();
    let before_last = full.iter().map(|m| m.version).filter(|v| *v < last).max().unwrap();
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < last).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('alpha', 'task', 'active', '/t/1', 1, 2)").execute(&pool).await.unwrap();
    pool.close().await;

    let live = nier::db::connect(&path).await.unwrap();
    let made = backups(dir.path());
    assert_eq!(made.len(), 1, "{made:?}");
    assert!(made[0].starts_with(&format!("old.db.before-{before_last}-")), "{made:?}");
    assert_eq!(nier::db::applied_migration(&live).await.unwrap(), last);

    let copy = SqlitePoolOptions::new().max_connections(1).connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join(&made[0])).read_only(true)).await.unwrap();
    assert_eq!(nier::db::applied_migration(&copy).await.unwrap(), before_last, "the copy is the database before the run");
    let name: String = sqlx::query_scalar("SELECT name FROM topics WHERE id = 1").fetch_one(&copy).await.unwrap();
    assert_eq!(name, "alpha");
    copy.close().await;
    live.close().await;

    let again = nier::db::connect(&path).await.unwrap();
    again.close().await;
    assert_eq!(backups(dir.path()).len(), 1, "nothing pending, no new copy");
}

#[tokio::test]
async fn a_new_copy_keeps_only_the_two_newest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let last = full.iter().map(|m| m.version).max().unwrap();
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < last).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    pool.close().await;
    for stamp in ["old.db.before-3-1000", "old.db.before-4-2000", "old.db.before-5-3000"] {
        std::fs::write(dir.path().join(stamp), b"x").unwrap();
    }
    std::fs::write(dir.path().join("other.db.before-1-10"), b"x").unwrap();

    nier::db::connect(&path).await.unwrap().close().await;
    let left = backups(dir.path());
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&"old.db.before-5-3000".to_string()), "{left:?}");
    assert!(!left.iter().any(|n| n.ends_with("-1000") || n.ends_with("-2000")), "{left:?}");
    assert!(dir.path().join("other.db.before-1-10").exists(), "another database's copies stay");
}

#[tokio::test]
async fn a_new_database_gets_no_copy() {
    let dir = tempfile::tempdir().unwrap();
    let pool = nier::db::connect(&dir.path().join("old.db")).await.unwrap();
    pool.close().await;
    assert!(backups(dir.path()).is_empty());
}
