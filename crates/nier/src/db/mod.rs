pub mod agent;
pub mod bugs;
pub mod events;
pub mod held;
pub mod items;
pub mod migrate;
pub mod pending;
pub mod perm_rules;
pub mod slots;
pub mod sort;
pub mod sessions;
pub mod topics;
pub mod transcripts;
pub mod warmups;
pub mod workers;

use sqlx::SqlitePool;

pub type Pool = SqlitePool;
pub type DbError = sqlx::Error;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::path::Path;
use std::str::FromStr;

pub async fn connect(path: &Path) -> Result<SqlitePool, sqlx::Error> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_secs(5));
    let pool = SqlitePoolOptions::new().max_connections(8).connect_with(options).await?;
    backup_before_migrations(&pool, path).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

async fn backup_before_migrations(pool: &SqlitePool, path: &Path) -> Result<(), sqlx::Error> {
    let tracked: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'").fetch_one(pool).await?;
    if tracked == 0 {
        return Ok(());
    }
    let applied: Vec<i64> = sqlx::query_scalar("SELECT version FROM _sqlx_migrations WHERE success = 1").fetch_all(pool).await?;
    if sqlx::migrate!("./migrations").iter().all(|m| applied.contains(&m.version)) {
        return Ok(());
    }
    let version = applied.iter().copied().max().unwrap_or(0);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dest = path.with_file_name(format!("{name}.before-{version}-{}", now_ms()));
    sqlx::query("VACUUM INTO ?").bind(dest.to_string_lossy().into_owned()).execute(pool).await?;
    tracing::info!(backup = %dest.display(), "database copied before pending migrations");
    Ok(())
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
        format!("DELETE FROM events WHERE thread_id IN ({t})"),
        format!("DELETE FROM pending WHERE thread_id IN ({t})"),
        format!("DELETE FROM held_messages WHERE thread_id IN ({t})"),
        format!("DELETE FROM warmups WHERE thread_id IN ({t}) OR topic_id IN ({p})"),
        format!("DELETE FROM workers WHERE thread_id IN ({t})"),
        format!("DELETE FROM items WHERE topic_id IN ({p}) OR thread_id IN ({t}) OR target_topic_id IN ({p})"),
        format!("DELETE FROM transcripts WHERE parent_id IN (SELECT id FROM transcripts WHERE topic_id IN ({p}) OR thread_id IN ({t}))"),
        format!("DELETE FROM transcripts WHERE topic_id IN ({p}) OR thread_id IN ({t})"),
        format!("DELETE FROM perm_rules WHERE topic_id IN ({p})"),
        format!("UPDATE slots SET topic_id = NULL, pinned = 0 WHERE topic_id IN ({p})"),
        format!("DELETE FROM topic_folders WHERE topic_id IN ({p})"),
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
    let options = SqliteConnectOptions::new().filename(snapshot).journal_mode(SqliteJournalMode::Delete).foreign_keys(false);
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(options).await?;
    let result = async {
        let mut tx = pool.begin().await?;
        for sql in mirror_scrub() {
            sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await?;
        }
        sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.input', ?) WHERE kind = 'tool_call'").bind(mark).execute(&mut *tx).await?;
        sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.content', ?) WHERE kind = 'tool_result'").bind(mark).execute(&mut *tx).await?;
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

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
