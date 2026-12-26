use super::{DbError, Pool};
use futures_util::TryStreamExt;
use serde_json::{Map, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{AssertSqlSafe, Row, Sqlite, Transaction};
use std::path::Path;

pub type JsonRow = Map<String, Value>;
pub type Tx = Transaction<'static, Sqlite>;

pub const EXPORT_TABLES: [&str; 14] = [
    "topics",
    "threads",
    "transcripts",
    "events",
    "events_fts",
    "workers",
    "pending",
    "items",
    "item_links",
    "topic_folders",
    "perm_rules",
    "topic_auto_items_off",
    "sort_proposals",
    "sort_runs",
];

fn list(ids: &[i64]) -> String {
    if ids.is_empty() {
        return "NULL".into();
    }
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

pub async fn open_read_only(path: &Path) -> Result<Pool, DbError> {
    let options = SqliteConnectOptions::new().filename(path).read_only(true).busy_timeout(std::time::Duration::from_secs(30));
    SqlitePoolOptions::new().max_connections(2).connect_with(options).await
}

pub async fn open_target(path: &Path) -> Result<Pool, DbError> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(std::time::Duration::from_secs(30));
    SqlitePoolOptions::new().max_connections(2).connect_with(options).await
}

pub async fn topic_ids_present(pool: &Pool, ids: &[i64]) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar(AssertSqlSafe(format!("SELECT id FROM topics WHERE id IN ({}) ORDER BY id", list(ids)))).fetch_all(pool).await
}

pub async fn live_worker_threads(pool: &Pool, topics: &[i64]) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar(AssertSqlSafe(format!("SELECT w.thread_id FROM workers w JOIN threads t ON t.id = w.thread_id WHERE w.state <> 'dead' AND t.topic_id IN ({}) ORDER BY w.id", list(topics))))
        .fetch_all(pool)
        .await
}

pub async fn column_names(pool: &Pool, table: &str) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar(AssertSqlSafe(format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid"))).fetch_all(pool).await
}

fn filter(table: &str, topics: &[i64]) -> String {
    let t = list(topics);
    let threads = format!("SELECT id FROM threads WHERE topic_id IN ({t})");
    match table {
        "topics" => format!("id IN ({t})"),
        "threads" => format!("topic_id IN ({t})"),
        "transcripts" => format!("topic_id IN ({t}) OR thread_id IN ({threads})"),
        "events" => format!("thread_id IN ({threads})"),
        "workers" => format!("session_id IS NOT NULL AND session_id <> '' AND thread_id IN ({threads})"),
        "pending" => format!("answered IS NOT NULL AND thread_id IN ({threads})"),
        "items" => format!("topic_id IN ({t}) OR thread_id IN ({threads})"),
        "item_links" => format!("item_id IN (SELECT id FROM items WHERE topic_id IN ({t}) OR thread_id IN ({threads}))"),
        "topic_folders" | "perm_rules" | "topic_auto_items_off" => format!("topic_id IN ({t})"),
        "sort_proposals" => format!("state <> 'pending' AND ((subject = 'topic' AND topic_id IN ({t})) OR subject = 'session_group')"),
        _ => "0".into(),
    }
}

fn order(table: &str) -> &'static str {
    match table {
        "events" => "thread_id, seq",
        "topic_auto_items_off" => "topic_id",
        "item_links" => "item_id, after_id",
        _ => "id",
    }
}

async fn dump_sql(pool: &Pool, table: &str, where_sql: &str, order_sql: &str, sink: &mut dyn FnMut(String) -> std::io::Result<()>) -> Result<i64, DbError> {
    let cols = column_names(pool, table).await?;
    let pairs = cols.iter().map(|c| format!("'{c}', \"{c}\"")).collect::<Vec<_>>().join(", ");
    let sql = format!("SELECT json_object({pairs}) FROM {table} WHERE {where_sql} ORDER BY {order_sql}");
    let mut rows = sqlx::query(AssertSqlSafe(sql)).fetch(pool);
    let mut n = 0;
    while let Some(row) = rows.try_next().await? {
        sink(row.try_get::<String, _>(0)?).map_err(|e| sqlx::Error::Io(e))?;
        n += 1;
    }
    Ok(n)
}

pub async fn dump(pool: &Pool, table: &str, topics: &[i64], sink: &mut dyn FnMut(String) -> std::io::Result<()>) -> Result<i64, DbError> {
    match table {
        "events_fts" => {
            let threads = format!("SELECT id FROM threads WHERE topic_id IN ({})", list(topics));
            let sql = format!("SELECT json_object('rowid', rowid, 'text', text, 'thread_id', thread_id, 'topic_id', topic_id) FROM events_fts WHERE rowid IN (SELECT id FROM events WHERE thread_id IN ({threads})) ORDER BY rowid");
            let mut rows = sqlx::query(AssertSqlSafe(sql)).fetch(pool);
            let mut n = 0;
            while let Some(row) = rows.try_next().await? {
                sink(row.try_get::<String, _>(0)?).map_err(|e| sqlx::Error::Io(e))?;
                n += 1;
            }
            Ok(n)
        }
        _ => dump_sql(pool, table, &filter(table, topics), order(table), sink).await,
    }
}

pub async fn dump_ids(pool: &Pool, table: &str, ids: &[i64], sink: &mut dyn FnMut(String) -> std::io::Result<()>) -> Result<i64, DbError> {
    dump_sql(pool, table, &format!("id IN ({})", list(ids)), "id", sink).await
}

fn bind_value<'q>(q: sqlx::query::Query<'q, Sqlite, sqlx::sqlite::SqliteArguments>, v: &Value) -> sqlx::query::Query<'q, Sqlite, sqlx::sqlite::SqliteArguments> {
    match v {
        Value::Null => q.bind(None::<i64>),
        Value::Bool(b) => q.bind(*b as i64),
        Value::Number(n) => match n.as_i64() {
            Some(i) => q.bind(i),
            None => q.bind(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => q.bind(s.clone()),
        other => q.bind(other.to_string()),
    }
}

pub async fn insert_row(tx: &mut Tx, table: &str, row: &JsonRow) -> Result<i64, DbError> {
    let cols: Vec<String> = row.keys().map(|k| format!("\"{k}\"")).collect();
    let marks = vec!["?"; row.len()].join(", ");
    let sql = format!("INSERT INTO {table} ({}) VALUES ({marks})", cols.join(", "));
    let mut q = sqlx::query(AssertSqlSafe(sql));
    for v in row.values() {
        q = bind_value(q, v);
    }
    Ok(q.execute(&mut **tx).await?.last_insert_rowid())
}

pub async fn insert_fts(tx: &mut Tx, rowid: i64, text: &str, thread_id: i64, topic_id: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO events_fts (rowid, text, thread_id, topic_id) VALUES (?, ?, ?, ?)").bind(rowid).bind(text).bind(thread_id).bind(topic_id).execute(&mut **tx).await?;
    Ok(())
}

pub async fn insert_link(tx: &mut Tx, item_id: i64, after_id: i64) -> Result<(), DbError> {
    sqlx::query("INSERT OR IGNORE INTO item_links (item_id, after_id) VALUES (?, ?)").bind(item_id).bind(after_id).execute(&mut **tx).await?;
    Ok(())
}

pub async fn set_column(tx: &mut Tx, table: &str, column: &str, id: i64, value: Option<i64>) -> Result<(), DbError> {
    sqlx::query(AssertSqlSafe(format!("UPDATE {table} SET {column} = ? WHERE id = ?"))).bind(value).bind(id).execute(&mut **tx).await?;
    Ok(())
}

pub async fn set_text(tx: &mut Tx, table: &str, column: &str, id: i64, value: &str) -> Result<(), DbError> {
    sqlx::query(AssertSqlSafe(format!("UPDATE {table} SET {column} = ? WHERE id = ?"))).bind(value).bind(id).execute(&mut **tx).await?;
    Ok(())
}

pub async fn topic_named(pool: &Pool, name: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM topics WHERE name = ?").bind(name).fetch_optional(pool).await
}

pub async fn topic_imported_before(pool: &Pool, name: &str, created: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM topics WHERE created = ?2 AND substr(name, 1, length(?1)) = ?1 ORDER BY id LIMIT 1").bind(name).bind(created).fetch_optional(pool).await
}

pub async fn topic_name_taken(tx: &mut Tx, name: &str) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM topics WHERE name = ?").bind(name).fetch_one(&mut **tx).await? > 0)
}

pub async fn transcript_exists(pool: &Pool, engine: &str, session_id: &str, agent_id: &str) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM transcripts WHERE engine = ? AND session_id = ? AND agent_id = ?").bind(engine).bind(session_id).bind(agent_id).fetch_one(pool).await? > 0)
}

pub async fn event_uuid_exists(pool: &Pool, uuid: &str) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM events WHERE source_uuid = ?").bind(uuid).fetch_one(pool).await? > 0)
}

pub async fn open_item_source_taken(tx: &mut Tx, file: &str, text: &str) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM items WHERE source_file = ? AND source_text = ? AND state IN ('open', 'selected')").bind(file).bind(text).fetch_one(&mut **tx).await? > 0)
}

pub async fn folder_path_taken(tx: &mut Tx, path: &str) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM topic_folders WHERE path = ?").bind(path).fetch_one(&mut **tx).await? > 0)
}
