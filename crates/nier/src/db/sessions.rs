use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow)]
pub struct SessionRow {
    pub id_hash: String,
    pub user: String,
    pub device: String,
    pub created: i64,
    pub last_seen: i64,
}

pub async fn insert(pool: &Pool, id_hash: &str, user: &str, device: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO sessions (id_hash, user, device, created, last_seen) VALUES (?, ?, ?, ?, ?)").bind(id_hash).bind(user).bind(device).bind(now).bind(now).execute(pool).await?;
    Ok(())
}

pub async fn get(pool: &Pool, id_hash: &str) -> Result<Option<SessionRow>, DbError> {
    sqlx::query_as("SELECT id_hash, user, device, created, last_seen FROM sessions WHERE id_hash = ?").bind(id_hash).fetch_optional(pool).await
}

pub async fn touch(pool: &Pool, id_hash: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE sessions SET last_seen = ? WHERE id_hash = ?").bind(now).bind(id_hash).execute(pool).await?;
    Ok(())
}

pub async fn devices(pool: &Pool) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar("SELECT DISTINCT device FROM sessions ORDER BY device").fetch_all(pool).await
}

pub async fn delete_device(pool: &Pool, device: &str) -> Result<u64, DbError> {
    Ok(sqlx::query("DELETE FROM sessions WHERE device = ?").bind(device).execute(pool).await?.rows_affected())
}
