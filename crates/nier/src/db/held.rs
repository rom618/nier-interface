use super::{DbError, Pool};
use serde::Serialize;
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Clone, Debug, PartialEq, Serialize, FromRow, ToSchema)]
pub struct HeldRow {
    pub id: i64,
    pub text: String,
    pub created: i64,
}

pub async fn insert(pool: &Pool, thread_id: i64, text: &str, now: i64) -> Result<i64, DbError> {
    let r = sqlx::query("INSERT INTO held_messages (thread_id, text, created) VALUES (?, ?, ?)").bind(thread_id).bind(text).bind(now).execute(pool).await?;
    Ok(r.last_insert_rowid())
}

pub async fn list(pool: &Pool, thread_id: i64) -> Result<Vec<HeldRow>, DbError> {
    sqlx::query_as("SELECT id, text, created FROM held_messages WHERE thread_id = ? ORDER BY id").bind(thread_id).fetch_all(pool).await
}

pub async fn take(pool: &Pool, thread_id: i64, id: i64) -> Result<Option<HeldRow>, DbError> {
    sqlx::query_as("DELETE FROM held_messages WHERE id = ? AND thread_id = ? RETURNING id, text, created").bind(id).bind(thread_id).fetch_optional(pool).await
}

pub async fn take_all(pool: &Pool, thread_id: i64) -> Result<Vec<HeldRow>, DbError> {
    let mut rows: Vec<HeldRow> = sqlx::query_as("DELETE FROM held_messages WHERE thread_id = ? RETURNING id, text, created").bind(thread_id).fetch_all(pool).await?;
    rows.sort_by_key(|r| r.id);
    Ok(rows)
}

pub async fn threads_older_than(pool: &Pool, cutoff: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT DISTINCT thread_id FROM held_messages WHERE created < ?").bind(cutoff).fetch_all(pool).await
}
