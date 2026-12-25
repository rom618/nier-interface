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

    let copy = SqlitePoolOptions::new().max_connections(1).connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join(&made[0])).read_only(true).immutable(true)).await.unwrap();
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
    std::fs::write(dir.path().join("old.db.before-5-4000.partial"), b"x").unwrap();
    std::fs::write(dir.path().join("other.db.before-1-20.partial"), b"x").unwrap();

    nier::db::connect(&path).await.unwrap().close().await;
    let left = backups(dir.path());
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&"old.db.before-5-3000".to_string()), "{left:?}");
    assert!(!left.iter().any(|n| n.ends_with("-1000") || n.ends_with("-2000")), "{left:?}");
    assert!(dir.path().join("other.db.before-1-10").exists(), "another database's copies stay");
    assert!(!dir.path().join("old.db.before-5-4000.partial").exists(), "an unfinished copy is removed");
    assert!(dir.path().join("other.db.before-1-20.partial").exists(), "another database's unfinished copy stays");
}

#[tokio::test]
async fn a_new_database_gets_no_copy() {
    let dir = tempfile::tempdir().unwrap();
    let pool = nier::db::connect(&dir.path().join("old.db")).await.unwrap();
    pool.close().await;
    assert!(backups(dir.path()).is_empty());
}

#[tokio::test]
async fn a_consistent_copy_of_a_wal_database_holds_every_committed_row_and_passes_the_integrity_check() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.db");
    let pool = nier::db::connect(&path).await.unwrap();
    for i in 0..300 {
        sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES (?, 'task', 'active', ?, 1, 2)").bind(format!("t{i}")).bind(format!("/t/{i}")).execute(&pool).await.unwrap();
    }
    let wal = std::fs::metadata(dir.path().join("live.db-wal")).unwrap().len();
    assert!(wal > 0, "the writes must still be in the wal");

    let dest = dir.path().join("copy.db");
    nier::db::copy_consistent(&pool, &path, &dest).await.unwrap();
    assert_eq!(std::fs::metadata(dir.path().join("live.db-wal")).unwrap().len(), 0);
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('after', 'task', 'active', '/t/after', 1, 2)").execute(&pool).await.unwrap();

    let copy = SqlitePoolOptions::new().max_connections(1).connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&dest).read_only(true)).await.unwrap();
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&copy).await.unwrap();
    assert_eq!(check, "ok");
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM topics ORDER BY id").fetch_all(&copy).await.unwrap();
    assert_eq!(names, (0..300).map(|i| format!("t{i}")).collect::<Vec<_>>());
    let live: i64 = sqlx::query_scalar("SELECT count(*) FROM topics").fetch_one(&pool).await.unwrap();
    assert_eq!(live, 301);
    let applied = nier::db::applied_migration(&copy).await.unwrap();
    assert_eq!(applied, nier::db::applied_migration(&pool).await.unwrap());
}

#[tokio::test]
async fn a_copy_is_refused_when_a_reader_keeps_the_wal_from_being_checkpointed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.db");
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true).journal_mode(sqlx::sqlite::SqliteJournalMode::Wal).busy_timeout(std::time::Duration::from_millis(100));
    let pool = SqlitePoolOptions::new().max_connections(3).connect_with(options).await.unwrap();
    sqlx::query("CREATE TABLE t (x INTEGER)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO t VALUES (1)").execute(&pool).await.unwrap();
    let mut reader = pool.acquire().await.unwrap();
    sqlx::query("BEGIN").execute(&mut *reader).await.unwrap();
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM t").fetch_one(&mut *reader).await.unwrap();
    sqlx::query("INSERT INTO t VALUES (2)").execute(&pool).await.unwrap();

    let dest = dir.path().join("copy.db");
    let err = nier::db::copy_consistent(&pool, &path, &dest).await.unwrap_err();
    assert!(err.to_string().contains("wal checkpoint incomplete"), "{err}");
    assert!(!dest.exists());
}

#[tokio::test]
async fn a_copy_is_refused_when_a_commit_lands_between_the_checkpoint_and_the_write_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.db");
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true).journal_mode(sqlx::sqlite::SqliteJournalMode::Wal);
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(options.clone()).await.unwrap();
    let writer = SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
    sqlx::query("CREATE TABLE t (x INTEGER)").execute(&pool).await.unwrap();

    let (wal, runtime, other, mut written) = (dir.path().join("live.db-wal"), tokio::runtime::Handle::current(), writer.clone(), false);
    let mut conn = pool.acquire().await.unwrap();
    conn.lock_handle().await.unwrap().set_progress_handler(1, move || {
        if !written && std::fs::metadata(&wal).unwrap().len() == 0 {
            written = true;
            runtime.block_on(sqlx::query("INSERT INTO t VALUES (1)").execute(&other)).unwrap();
        }
        true
    });
    drop(conn);

    let dest = dir.path().join("copy.db.partial");
    let err = nier::db::copy_consistent(&pool, &path, &dest).await.unwrap_err();
    assert!(err.to_string().contains("another writer committed between the wal checkpoint and the write lock"), "{err}");
    assert!(!dest.exists());
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM t").fetch_one(&writer).await.unwrap();
    assert_eq!(rows, 1);
}

async fn database_before_last(path: &std::path::Path) -> i64 {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(path).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let last = full.iter().map(|m| m.version).max().unwrap();
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < last).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    pool.close().await;
    last
}

fn describe(stage: nier::db::Stage) -> String {
    match stage {
        nier::db::Stage::Open => "open".into(),
        nier::db::Stage::Backup { total, .. } => format!("backup {}", total > 0),
        nier::db::Stage::Migrate { pending } => format!("migrate {pending:?}"),
    }
}

#[tokio::test]
async fn connect_reporting_reports_open_backup_then_migrate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let last = database_before_last(&path).await;

    let seen = std::sync::Mutex::new(Vec::new());
    let copies = std::sync::Mutex::new(Vec::new());
    let pool = nier::db::connect_reporting(&path, &|stage| {
        if let nier::db::Stage::Backup { dest, pending, .. } = &stage {
            copies.lock().unwrap().push((dest.clone(), pending.clone()));
        }
        seen.lock().unwrap().push(describe(stage));
    })
    .await
    .unwrap();
    pool.close().await;

    assert_eq!(*seen.lock().unwrap(), vec!["open".to_string(), "backup true".to_string(), format!("migrate [{last}]")]);
    let made = backups(dir.path());
    assert_eq!(made.len(), 1, "{made:?}");
    let copies = copies.lock().unwrap();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].0, dir.path().join(format!("{}.partial", made[0])));
    assert_eq!(copies[0].1, vec![last]);
}

#[cfg(unix)]
#[tokio::test]
async fn the_process_holds_its_lock_on_the_database_after_a_backup() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    database_before_last(&path).await;
    let pool = nier::db::connect(&path).await.unwrap();
    assert_eq!(backups(dir.path()).len(), 1);

    let file = format!(":{}", std::fs::metadata(&path).unwrap().ino());
    let me = std::process::id().to_string();
    let locks = std::fs::read_to_string("/proc/locks").unwrap();
    assert!(locks.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).any(|f| f[1] == "POSIX" && f[4] == me && f[5].ends_with(&file)), "the backup left the database unlocked:\n{locks}");
    pool.close().await;
}

#[tokio::test]
async fn nothing_pending_reports_only_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    nier::db::connect(&path).await.unwrap().close().await;

    let seen = std::sync::Mutex::new(Vec::new());
    nier::db::connect_reporting(&path, &|stage| seen.lock().unwrap().push(describe(stage))).await.unwrap().close().await;
    assert_eq!(*seen.lock().unwrap(), vec!["open".to_string()]);
}

#[tokio::test]
async fn unknown_applied_lists_versions_this_binary_does_not_know() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let pool = nier::db::connect(&path).await.unwrap();
    assert_eq!(nier::db::unknown_applied(&path).await.unwrap(), Vec::<i64>::new());

    sqlx::query("INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (99999, 'future', 1, x'00', 0)").execute(&pool).await.unwrap();
    assert_eq!(nier::db::unknown_applied(&path).await.unwrap(), vec![99999]);
    pool.close().await;
}
