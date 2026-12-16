use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow, serde::Serialize, utoipa::ToSchema)]
pub struct WarmupRow {
    pub id: i64,
    pub thread_id: i64,
    pub topic_id: i64,
    pub session_id: String,
    pub ts: i64,
    pub ok: bool,
    pub cache_read: i64,
    pub input: i64,
    pub output: i64,
    pub reason: Option<String>,
}

pub struct NewWarmup<'a> {
    pub thread_id: i64,
    pub topic_id: i64,
    pub session_id: &'a str,
    pub ts: i64,
    pub ok: bool,
    pub cache_read: i64,
    pub input: i64,
    pub output: i64,
    pub reason: Option<&'a str>,
}

pub async fn insert(pool: &Pool, w: &NewWarmup<'_>) -> Result<(), DbError> {
    sqlx::query("INSERT INTO warmups (thread_id, topic_id, session_id, ts, ok, cache_read, input, output, reason) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(w.thread_id)
        .bind(w.topic_id)
        .bind(w.session_id)
        .bind(w.ts)
        .bind(w.ok)
        .bind(w.cache_read)
        .bind(w.input)
        .bind(w.output)
        .bind(w.reason)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn for_thread(pool: &Pool, thread_id: i64, limit: i64) -> Result<Vec<WarmupRow>, DbError> {
    sqlx::query_as("SELECT id, thread_id, topic_id, session_id, ts, ok, cache_read, input, output, reason FROM warmups WHERE thread_id = ? ORDER BY id DESC LIMIT ?").bind(thread_id).bind(limit).fetch_all(pool).await
}

pub async fn last_ts(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(ts) FROM warmups WHERE thread_id = ? AND ok = 1").bind(thread_id).fetch_one(pool).await
}

pub async fn last_ok_ts_of_session(pool: &Pool, session: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(ts) FROM warmups WHERE session_id = ? AND ok = 1").bind(session).fetch_one(pool).await
}

#[derive(Debug, FromRow)]
pub struct TokenSums {
    pub session_id: String,
    pub topic_id: i64,
    pub input: i64,
    pub cache_write: i64,
    pub cache_read: i64,
    pub output: i64,
}

pub async fn real_usage_by_session(pool: &Pool) -> Result<Vec<TokenSums>, DbError> {
    sqlx::query_as(
        "SELECT json_extract(e.body_json, '$.session_id') AS session_id, t.topic_id AS topic_id,
                COALESCE(SUM(json_extract(e.body_json, '$.input')), 0) AS input,
                COALESCE(SUM(json_extract(e.body_json, '$.cache_write')), 0) AS cache_write,
                COALESCE(SUM(json_extract(e.body_json, '$.cache_read')), 0) AS cache_read,
                COALESCE(SUM(json_extract(e.body_json, '$.output')), 0) AS output
         FROM events e JOIN threads t ON t.id = e.thread_id
         WHERE e.kind = 'usage' AND json_extract(e.body_json, '$.session_id') IS NOT NULL
         GROUP BY session_id, t.topic_id",
    )
    .fetch_all(pool)
    .await
}

pub async fn warm_usage_by_session(pool: &Pool) -> Result<Vec<TokenSums>, DbError> {
    sqlx::query_as("SELECT session_id, topic_id, COALESCE(SUM(input), 0) AS input, 0 AS cache_write, COALESCE(SUM(cache_read), 0) AS cache_read, COALESCE(SUM(output), 0) AS output FROM warmups WHERE ok = 1 GROUP BY session_id, topic_id").fetch_all(pool).await
}

pub async fn sessions_by_topic(pool: &Pool, since_ms: i64) -> Result<Vec<(i64, String)>, DbError> {
    sqlx::query_as(
        "SELECT t.topic_id, w.session_id FROM workers w JOIN threads t ON t.id = w.thread_id WHERE w.session_id IS NOT NULL AND w.last_activity >= ? \
         UNION SELECT topic_id, session_id FROM warmups WHERE ts >= ? \
         UNION SELECT topic_id, session_id FROM transcripts WHERE topic_id IS NOT NULL AND state = 'linked' AND agent_id = '' AND (ended IS NULL OR ended >= ?)",
    )
    .bind(since_ms)
    .bind(since_ms)
    .bind(since_ms)
    .fetch_all(pool)
    .await
}
