pub mod agent;
pub mod app_logs;
pub mod auto_item_checks;
pub mod bugs;
pub mod bundle;
pub mod ccflare;
pub mod client_ids;
pub mod events;
pub mod held;
pub mod item_links;
pub mod item_wake;
pub mod items;
pub mod laposte;
pub mod migrate;
pub mod pending;
pub mod perm_rules;
pub mod search_all;
pub mod slots;
pub mod sort;
pub mod sessions;
pub mod tasks;
pub mod topics;
pub mod transcripts;
pub mod warmups;
pub mod workers;

use crate::platform::files;
use sqlx::SqlitePool;

pub type Pool = SqlitePool;
pub type DbError = sqlx::Error;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub enum Stage {
    Open,
    Backup { dest: PathBuf, total: u64, pending: Vec<i64> },
    Migrate { pending: Vec<i64> },
}

pub async fn connect(path: &Path) -> Result<SqlitePool, sqlx::Error> {
    connect_reporting(path, &|_| {}).await
}

pub async fn connect_reporting(path: &Path, report: &(dyn Fn(Stage) + Send + Sync)) -> Result<SqlitePool, sqlx::Error> {
    report(Stage::Open);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(sqlx::sqlite::SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_secs(30));
    let mut pool = SqlitePoolOptions::new().max_connections(8).connect_with(options.clone()).await?;
    let pending = pending_versions(&pool).await?;
    backup_before_migrations(&pool, path, &pending, report).await?;
    if !pending.is_empty() {
        // The backup closes a descriptor on the live file, which drops this process's POSIX locks: only fresh connections hold them again.
        pool.close().await;
        pool = SqlitePoolOptions::new().max_connections(8).connect_with(options).await?;
        report(Stage::Migrate { pending });
    }
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Takes the write lock at BEGIN: a deferred transaction that reads first fails with SQLITE_BUSY_SNAPSHOT (517) when another writer commits before its first write, and busy_timeout cannot retry that.
pub async fn begin_write(pool: &SqlitePool) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, sqlx::Error> {
    pool.begin_with("BEGIN IMMEDIATE").await
}

async fn applied_versions(pool: &SqlitePool) -> Result<Option<Vec<i64>>, sqlx::Error> {
    let tracked: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'").fetch_one(pool).await?;
    if tracked == 0 {
        return Ok(None);
    }
    Ok(Some(sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success = 1").fetch_all(pool).await?))
}

async fn pending_versions(pool: &SqlitePool) -> Result<Vec<i64>, sqlx::Error> {
    let applied = applied_versions(pool).await?.unwrap_or_default();
    Ok(sqlx::migrate!("./migrations").iter().map(|m| m.version).filter(|v| !applied.contains(v)).collect())
}

/// Versions applied in the database at `path` that this binary does not embed: such a database refuses this binary at start.
pub async fn unknown_applied(path: &Path) -> Result<Vec<i64>, sqlx::Error> {
    let options = SqliteConnectOptions::new().filename(path).read_only(true);
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(options).await?;
    let applied = applied_versions(&pool).await?.unwrap_or_default();
    pool.close().await;
    let known: Vec<i64> = sqlx::migrate!("./migrations").iter().map(|m| m.version).collect();
    Ok(applied.into_iter().filter(|v| !known.contains(v)).collect())
}

async fn backup_before_migrations(pool: &SqlitePool, path: &Path, pending: &[i64], report: &(dyn Fn(Stage) + Send + Sync)) -> Result<(), sqlx::Error> {
    let Some(applied) = applied_versions(pool).await? else {
        return Ok(());
    };
    if pending.is_empty() {
        return Ok(());
    }
    let version = applied.iter().copied().max().unwrap_or(0);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    remove_partial_copies(path, &name)?;
    let final_name = format!("{name}.before-{version}-{}", now_ms());
    let dest = path.with_file_name(&final_name);
    let partial = path.with_file_name(format!("{final_name}.partial"));
    let pages: i64 = sqlx::query_scalar("PRAGMA page_count").fetch_one(pool).await?;
    let page_size: i64 = sqlx::query_scalar("PRAGMA page_size").fetch_one(pool).await?;
    report(Stage::Backup { dest: partial.clone(), total: (pages * page_size) as u64, pending: pending.to_vec() });
    copy_consistent(pool, path, &partial).await?;
    std::fs::rename(&partial, &dest)?;
    files::sync_dir(parent_dir(path))?;
    tracing::info!(backup = %dest.display(), "database copied before pending migrations");
    prune_backups(path, &name);
    Ok(())
}

pub async fn copy_consistent(pool: &SqlitePool, live: &Path, dest: &Path) -> Result<(), sqlx::Error> {
    let mut conn = pool.acquire().await?;
    let (busy, log, checkpointed): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)").fetch_one(&mut *conn).await?;
    if busy != 0 || log != checkpointed {
        return Err(sqlx::Error::Protocol(format!("wal checkpoint incomplete before the copy: busy {busy}, log {log}, checkpointed {checkpointed}")));
    }
    sqlx::query("BEGIN IMMEDIATE").execute(&mut *conn).await?;
    let copied = copy_under_write_lock(live, dest).await;
    let committed = sqlx::query("COMMIT").execute(&mut *conn).await;
    let Err(error) = copied.and(committed.map(drop)) else {
        return Ok(());
    };
    match std::fs::remove_file(dest) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(sqlx::Error::Io(std::io::Error::other(format!("{error}; the partial copy {} was not removed: {e}", dest.display())))),
        _ => Err(error),
    }
}

async fn copy_under_write_lock(live: &Path, dest: &Path) -> Result<(), sqlx::Error> {
    let mut wal = live.as_os_str().to_owned();
    wal.push("-wal");
    let wal = PathBuf::from(wal);
    if wal.try_exists()? {
        let left = std::fs::metadata(&wal)?.len();
        if left != 0 {
            return Err(sqlx::Error::Protocol(format!("another writer committed between the wal checkpoint and the write lock: {} holds {left} bytes, not copying", wal.display())));
        }
    }
    let (live, dest) = (live.to_path_buf(), dest.to_path_buf());
    tokio::task::spawn_blocking(move || {
        std::fs::copy(&live, &dest)?;
        files::sync_file(&dest)
    })
    .await
    .map_err(std::io::Error::other)?
    .map_err(sqlx::Error::Io)
}

fn parent_dir(path: &Path) -> &Path {
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

fn remove_partial_copies(path: &Path, name: &str) -> std::io::Result<()> {
    let prefix = format!("{name}.before-");
    for entry in std::fs::read_dir(parent_dir(path))? {
        let entry = entry?;
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.starts_with(&prefix) && file.ends_with(".partial") {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

const KEPT_BACKUPS: usize = 2;

fn prune_backups(path: &Path, name: &str) {
    let Some(dir) = path.parent() else { return };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let prefix = format!("{name}.before-");
    let mut found: Vec<(u64, std::path::PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let stamp = file.strip_prefix(&prefix)?.rsplit_once('-')?.1.parse::<u64>().ok()?;
            Some((stamp, e.path()))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, old) in found.into_iter().skip(KEPT_BACKUPS) {
        match std::fs::remove_file(&old) {
            Ok(()) => tracing::info!(backup = %old.display(), "old pre-migration copy removed"),
            Err(e) => tracing::warn!(backup = %old.display(), error = %e, "old pre-migration copy not removed"),
        }
    }
}

#[derive(Clone, Default)]
pub struct Swap(std::sync::Arc<std::sync::Mutex<Option<std::time::Instant>>>);

impl Swap {
    pub fn mark(&self) {
        *self.0.lock().unwrap() = Some(std::time::Instant::now());
    }

    fn is_stale(&self, age: std::time::Duration) -> bool {
        self.0.lock().unwrap().is_some_and(|at| age >= at.elapsed())
    }
}

pub async fn connect_mirror(path: &Path, swap: &Swap) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::new().filename(path).read_only(true).immutable(true).foreign_keys(true);
    let swap = swap.clone();
    let pool = SqlitePoolOptions::new().max_connections(8).acquire_timeout(std::time::Duration::from_secs(3)).before_acquire(move |_, meta| {
        let stale = swap.is_stale(meta.age);
        Box::pin(async move { Ok(!stale) })
    });
    if path.exists() { pool.connect_with(options).await } else { Ok(pool.connect_lazy_with(options)) }
}

pub async fn vacuum_into(live: &Path, dest: &Path) -> Result<(), sqlx::Error> {
    let options = SqliteConnectOptions::new().filename(live).read_only(true).busy_timeout(std::time::Duration::from_secs(30));
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(options).await?;
    let result = sqlx::query("VACUUM INTO ?").bind(dest.to_string_lossy().into_owned()).execute(&pool).await;
    pool.close().await;
    result.map(|_| ())
}

const PRIVATE_TOPICS: &str = "SELECT id FROM topics WHERE private = 1";
const PRIVATE_THREADS: &str = "SELECT id FROM threads WHERE topic_id IN (SELECT id FROM topics WHERE private = 1)";

fn mirror_scrub() -> Vec<String> {
    let (p, t) = (PRIVATE_TOPICS, PRIVATE_THREADS);
    vec![
        format!("DELETE FROM events_fts WHERE rowid IN (SELECT id FROM events WHERE thread_id IN ({t})) OR topic_id IN ({p}) OR thread_id IN ({t})"),
        "INSERT INTO events_fts(events_fts) VALUES('optimize')".to_string(),
        format!("DELETE FROM events WHERE thread_id IN ({t})"),
        format!("DELETE FROM pending WHERE thread_id IN ({t})"),
        format!("DELETE FROM held_messages WHERE thread_id IN ({t})"),
        format!("DELETE FROM auto_item_checks WHERE thread_id IN ({t})"),
        format!("DELETE FROM message_client_ids WHERE thread_id IN ({t})"),
        format!("DELETE FROM warmups WHERE thread_id IN ({t}) OR topic_id IN ({p})"),
        format!("DELETE FROM workers WHERE thread_id IN ({t})"),
        format!("DELETE FROM laposte_messages WHERE send_topic_id IN ({p}) OR card_id IN (SELECT id FROM items WHERE topic_id IN ({p}) OR thread_id IN ({t})) OR topic_item_id IN (SELECT id FROM items WHERE topic_id IN ({p}) OR thread_id IN ({t}))"),
        format!("DELETE FROM laposte_convs WHERE topic_id IN ({p}) OR thread_id IN ({t})"),
        format!("DELETE FROM item_wakes WHERE topic_id IN ({p}) OR thread_id IN ({t})"),
        format!("DELETE FROM item_links WHERE item_id IN (SELECT id FROM items WHERE topic_id IN ({p}) OR thread_id IN ({t}) OR target_topic_id IN ({p})) OR after_id IN (SELECT id FROM items WHERE topic_id IN ({p}) OR thread_id IN ({t}) OR target_topic_id IN ({p}))"),
        format!("DELETE FROM thread_task_items WHERE thread_id IN ({t})"),
        format!("DELETE FROM thread_tasks WHERE thread_id IN ({t})"),
        format!("DELETE FROM thread_task_links WHERE thread_id IN ({t})"),
        format!("DELETE FROM thread_task_steps WHERE thread_id IN ({t})"),
        format!("DELETE FROM items WHERE topic_id IN ({p}) OR thread_id IN ({t}) OR target_topic_id IN ({p})"),
        format!("DELETE FROM transcripts WHERE parent_id IN (SELECT id FROM transcripts WHERE topic_id IN ({p}) OR thread_id IN ({t}))"),
        format!("DELETE FROM transcripts WHERE topic_id IN ({p}) OR thread_id IN ({t})"),
        format!("DELETE FROM perm_rules WHERE topic_id IN ({p})"),
        format!("UPDATE slots SET topic_id = NULL, pinned = 0 WHERE topic_id IN ({p})"),
        format!("DELETE FROM topic_folders WHERE topic_id IN ({p})"),
        format!("DELETE FROM topic_auto_items_off WHERE topic_id IN ({p})"),
        format!("DELETE FROM agent_writes WHERE applied_id IN (SELECT id FROM sort_applied WHERE topic_id IN ({p}))"),
        format!("DELETE FROM sort_applied WHERE topic_id IN ({p})"),
        format!("DELETE FROM sort_proposals WHERE topic_id IN ({p})"),
        format!("UPDATE topics SET moved_to_thread = NULL WHERE moved_to_thread IN ({t})"),
        format!("UPDATE threads SET parent_thread_id = NULL WHERE parent_thread_id IN ({t})"),
        format!("DELETE FROM threads WHERE id IN ({t})"),
        "DELETE FROM topics WHERE private = 1".to_string(),
        "DELETE FROM bugs".to_string(),
    ]
}

pub async fn scrub_for_mirror(snapshot: &Path, mark: &str) -> Result<(), sqlx::Error> {
    let options = SqliteConnectOptions::new().filename(snapshot).journal_mode(SqliteJournalMode::Off).synchronous(sqlx::sqlite::SqliteSynchronous::Off).foreign_keys(false);
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(options).await?;
    let result = async {
        let mut tx = begin_write(&pool).await?;
        for sql in mirror_scrub() {
            sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await?;
        }
        sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.input', ?) WHERE kind = 'tool_call'").bind(mark).execute(&mut *tx).await?;
        sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.content', ?) WHERE kind = 'tool_result'").bind(mark).execute(&mut *tx).await?;
        sqlx::query("UPDATE pending SET payload_json = json_set(payload_json, '$.tool_input', ?, '$.permission_suggestions', ?) WHERE json_type(payload_json, '$.tool_input') IS NOT NULL").bind(mark).bind(mark).execute(&mut *tx).await?;
        sqlx::query("UPDATE pending SET answer_json = json_set(answer_json, '$.updated_input', ?) WHERE json_type(answer_json, '$.updated_input') IS NOT NULL").bind(mark).execute(&mut *tx).await?;
        sqlx::query("UPDATE items SET text = ?, short = ?, cmd = CASE WHEN cmd IS NULL THEN NULL ELSE ? END WHERE kind = 'permission' AND pending_id IS NOT NULL").bind(mark).bind(mark).bind(mark).execute(&mut *tx).await?;
        tx.commit().await?;
        sqlx::query("VACUUM").execute(&pool).await?;
        Ok::<(), sqlx::Error>(())
    }
    .await;
    pool.close().await;
    result
}

pub async fn private_topic_ids(live: &Path) -> Result<Vec<i64>, sqlx::Error> {
    let options = SqliteConnectOptions::new().filename(live).read_only(true).busy_timeout(std::time::Duration::from_secs(30));
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(options).await?;
    let result = sqlx::query_scalar(PRIVATE_TOPICS).fetch_all(&pool).await;
    pool.close().await;
    result
}

pub fn known_migration() -> i64 {
    sqlx::migrate!("./migrations").migrations.iter().map(|m| m.version).max().unwrap_or(0)
}

pub async fn applied_migration(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, Option<i64>>("SELECT MAX(version) FROM _sqlx_migrations WHERE success = 1").fetch_one(pool).await.map(|v| v.unwrap_or(0))
}

pub async fn ping(pool: &SqlitePool) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT 1").fetch_one(pool).await.is_ok()
}

pub use crate::util::time::now_ms;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_pushed_snapshot_has_no_private_topic_no_tool_bodies_and_no_bugs() {
        let dir = tempfile::tempdir().unwrap();
        let config = crate::config::Config::for_dir(dir.path());
        let pool = connect(&config.db_path).await.unwrap();
        for sql in [
            "INSERT INTO topics (id, name, kind, folder, created, updated, private) VALUES (1, 'open', 'task', '/t/1', 1, 1, 0), (2, 'secret', 'task', '/t/2', 1, 1, 1)",
            "INSERT INTO threads (id, topic_id, title, created) VALUES (10, 1, 'open', 1), (20, 2, 'secret', 1)",
            r#"INSERT INTO events (id, thread_id, seq, ts, kind, role, body_json) VALUES (100, 10, 1, 1, 'tool_call', 'assistant', '{"id":"t1","name":"Bash","input":{"command":"cat key"}}'), (101, 10, 2, 2, 'tool_result', 'tool', '{"tool_use_id":"t1","content":"hunter2","is_error":false}'), (200, 20, 1, 1, 'user_text', 'user', '{"text":"diary"}')"#,
            "INSERT INTO events_fts (rowid, text, thread_id, topic_id) VALUES (200, 'diary', 20, 2)",
            "INSERT INTO auto_item_checks (thread_id, event_id, reply, turn_started) VALUES (10, 101, 'open reply', 1), (20, 200, 'diary reply', 1)",
            "INSERT INTO items (kind, text, short, topic_id, thread_id, created, updated) VALUES ('later', 'secret item', 's', 2, 20, 1, 1)",
            "INSERT INTO bugs (fingerprint, kind, first, last, count) VALUES ('fp', 'Kind', 1, 1, 1)",
            r#"INSERT INTO pending (id, thread_id, kind, payload_json, created, answered, answer_json) VALUES (5, 10, 'permission', '{"tool_name":"Bash","tool_input":{"command":"cat key","description":"Read the key"},"permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"cat key"}]}]}', 1, NULL, NULL), (6, 10, 'question', '{"tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"cat key?"}]}}', 1, 2, '{"allow":true,"updated_input":{"questions":[{"question":"cat key?"}],"answers":{"cat key?":"yes"}}}')"#,
            "INSERT INTO items (kind, text, short, topic_id, thread_id, blocking, pending_id, cmd, created, updated) VALUES ('permission', 'Read the key', 'Read the key', 1, 10, 1, 5, 'cat key', 1, 1), ('later', 'water the plants', 'water', 1, 10, 0, NULL, NULL, 1, 1)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        pool.close().await;
        assert_eq!(private_topic_ids(&config.db_path).await.unwrap(), vec![2]);
        let snapshot = dir.path().join("snap.db");
        vacuum_into(&config.db_path, &snapshot).await.unwrap();
        scrub_for_mirror(&snapshot, crate::services::redact::MARK).await.unwrap();
        let mut wal = snapshot.as_os_str().to_owned();
        wal.push("-wal");
        assert!(!Path::new(&wal).exists());
        let snap = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&snapshot).read_only(true)).await.unwrap();
        let names: Vec<String> = sqlx::query_scalar("SELECT name FROM topics").fetch_all(&snap).await.unwrap();
        assert_eq!(names, ["open"]);
        let bodies: Vec<String> = sqlx::query_scalar("SELECT body_json FROM events ORDER BY id").fetch_all(&snap).await.unwrap();
        assert_eq!(bodies.len(), 2);
        assert!(bodies.iter().all(|b| b.contains("[private]") && !b.contains("cat key") && !b.contains("hunter2")), "{bodies:?}");
        assert!(bodies[0].contains("\"name\":\"Bash\""));
        for table in ["bugs", "events_fts"] {
            let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}"))).fetch_one(&snap).await.unwrap();
            assert_eq!(n, 0, "{table}");
        }
        let payloads: Vec<String> = sqlx::query_scalar("SELECT payload_json || coalesce(answer_json, '') FROM pending ORDER BY id").fetch_all(&snap).await.unwrap();
        assert_eq!(payloads.len(), 2);
        assert!(payloads.iter().all(|p| p.contains("[private]") && !p.contains("cat key") && !p.contains("Read the key")), "{payloads:?}");
        assert!(payloads[0].contains("\"tool_name\":\"Bash\""));
        let items: Vec<(String, String, Option<String>)> = sqlx::query_as("SELECT text, short, cmd FROM items ORDER BY id").fetch_all(&snap).await.unwrap();
        assert_eq!(items, [("[private]".to_string(), "[private]".to_string(), Some("[private]".to_string())), ("water the plants".to_string(), "water".to_string(), None)], "the private topic's item is gone, a permission item keeps no command");
        snap.close().await;
        let raw = std::fs::read(&snapshot).unwrap();
        assert!(!raw.windows(5).any(|w| w == b"diary") && !raw.windows(7).any(|w| w == b"hunter2") && !raw.windows(7).any(|w| w == b"cat key"), "deleted text is not left in free pages");
    }
}
