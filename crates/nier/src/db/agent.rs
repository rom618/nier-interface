use super::{DbError, Pool};
use serde::Serialize;
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Clone, Debug, FromRow)]
pub struct KeyRow {
    pub id: i64,
    pub name: String,
    pub hash: String,
    pub scope: String,
    pub created: i64,
    pub last_used: Option<i64>,
    pub revoked: Option<i64>,
}

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct WriteRow {
    pub id: i64,
    pub ts: i64,
    pub key_name: String,
    pub route: String,
    pub status: i64,
    pub summary: String,
    pub applied_id: Option<i64>,
}

#[derive(Clone, Debug, FromRow)]
pub struct AppliedRow {
    pub id: i64,
    pub proposal_id: Option<i64>,
    pub action: String,
    pub topic_id: Option<i64>,
    pub target: Option<String>,
    pub before_json: String,
    pub after_json: String,
    pub actor: String,
    pub applied: i64,
    pub undone: Option<i64>,
}

macro_rules! key_select {
    ($tail:literal) => {
        concat!("SELECT id, name, hash, scope, created, last_used, revoked FROM agent_keys ", $tail)
    };
}

macro_rules! applied_select {
    ($tail:literal) => {
        concat!("SELECT id, proposal_id, action, topic_id, target, before_json, after_json, actor, applied, undone FROM sort_applied ", $tail)
    };
}

pub async fn insert_key(pool: &Pool, name: &str, hash: &str, scope: &str, now: i64) -> Result<i64, DbError> {
    Ok(sqlx::query("INSERT INTO agent_keys (name, hash, scope, created) VALUES (?, ?, ?, ?)").bind(name).bind(hash).bind(scope).bind(now).execute(pool).await?.last_insert_rowid())
}

pub async fn live_key_by_hash(pool: &Pool, hash: &str) -> Result<Option<KeyRow>, DbError> {
    sqlx::query_as(key_select!("WHERE hash = ? AND revoked IS NULL")).bind(hash).fetch_optional(pool).await
}

pub async fn live_key_by_name(pool: &Pool, name: &str) -> Result<Option<KeyRow>, DbError> {
    sqlx::query_as(key_select!("WHERE name = ? AND revoked IS NULL")).bind(name).fetch_optional(pool).await
}

pub async fn touch_key(pool: &Pool, id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE agent_keys SET last_used = ? WHERE id = ?").bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn list_keys(pool: &Pool) -> Result<Vec<KeyRow>, DbError> {
    sqlx::query_as(key_select!("ORDER BY id")).fetch_all(pool).await
}

pub async fn revoke_key(pool: &Pool, name: &str, now: i64) -> Result<bool, DbError> {
    Ok(sqlx::query("UPDATE agent_keys SET revoked = ? WHERE name = ? AND revoked IS NULL").bind(now).bind(name).execute(pool).await?.rows_affected() == 1)
}

pub async fn revoke_worker_keys_without_live_worker(pool: &Pool, now: i64) -> Result<u64, DbError> {
    Ok(sqlx::query("UPDATE agent_keys SET revoked = ? WHERE revoked IS NULL AND name LIKE 'worker-%' AND NOT EXISTS (SELECT 1 FROM workers w WHERE 'worker-' || w.id = agent_keys.name AND w.state <> 'dead')")
        .bind(now)
        .execute(pool)
        .await?
        .rows_affected())
}

pub async fn insert_write(pool: &Pool, ts: i64, key_name: &str, route: &str, status: i64, summary: &str, applied_id: Option<i64>) -> Result<i64, DbError> {
    Ok(sqlx::query("INSERT INTO agent_writes (ts, key_name, route, status, summary, applied_id) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(ts)
        .bind(key_name)
        .bind(route)
        .bind(status)
        .bind(summary)
        .bind(applied_id)
        .execute(pool)
        .await?
        .last_insert_rowid())
}

pub async fn list_writes(pool: &Pool, limit: i64) -> Result<Vec<WriteRow>, DbError> {
    sqlx::query_as("SELECT id, ts, key_name, route, status, summary, applied_id FROM agent_writes ORDER BY id DESC LIMIT ?").bind(limit).fetch_all(pool).await
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_applied(pool: &Pool, proposal_id: Option<i64>, action: &str, topic_id: Option<i64>, target: Option<&str>, before_json: &str, after_json: &str, actor: &str, now: i64) -> Result<i64, DbError> {
    let mut conn = pool.acquire().await?;
    insert_applied_in(&mut conn, &NewApplied { proposal_id, action, topic_id, target, before_json, after_json, actor, now }).await
}

pub struct NewApplied<'a> {
    pub proposal_id: Option<i64>,
    pub action: &'a str,
    pub topic_id: Option<i64>,
    pub target: Option<&'a str>,
    pub before_json: &'a str,
    pub after_json: &'a str,
    pub actor: &'a str,
    pub now: i64,
}

pub async fn insert_applied_in(tx: &mut sqlx::SqliteConnection, a: &NewApplied<'_>) -> Result<i64, DbError> {
    Ok(sqlx::query("INSERT INTO sort_applied (proposal_id, action, topic_id, target, before_json, after_json, actor, applied) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(a.proposal_id)
        .bind(a.action)
        .bind(a.topic_id)
        .bind(a.target)
        .bind(a.before_json)
        .bind(a.after_json)
        .bind(a.actor)
        .bind(a.now)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid())
}

pub async fn get_applied(pool: &Pool, id: i64) -> Result<Option<AppliedRow>, DbError> {
    sqlx::query_as(applied_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn list_applied(pool: &Pool, limit: i64) -> Result<Vec<AppliedRow>, DbError> {
    sqlx::query_as(applied_select!("ORDER BY id DESC LIMIT ?")).bind(limit).fetch_all(pool).await
}

pub async fn standing_after(pool: &Pool, id: i64) -> Result<Vec<AppliedRow>, DbError> {
    sqlx::query_as(applied_select!("WHERE id > ? AND undone IS NULL ORDER BY id")).bind(id).fetch_all(pool).await
}

pub async fn mark_undone(pool: &Pool, id: i64, now: i64) -> Result<bool, DbError> {
    Ok(sqlx::query("UPDATE sort_applied SET undone = ? WHERE id = ? AND undone IS NULL").bind(now).bind(id).execute(pool).await?.rows_affected() == 1)
}
