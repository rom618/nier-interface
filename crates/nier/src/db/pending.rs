use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow)]
pub struct PendingRow {
    pub id: i64,
    pub thread_id: i64,
    pub worker_id: Option<i64>,
    pub kind: String,
    pub payload_json: String,
    pub created: i64,
    pub hook_lost: bool,
    pub answered: Option<i64>,
    pub answer_json: Option<String>,
    pub answered_by_session: Option<String>,
}

macro_rules! pending_select {
    ($tail:literal) => {
        concat!("SELECT id, thread_id, worker_id, kind, payload_json, created, hook_lost, answered, answer_json, answered_by_session FROM pending ", $tail)
    };
}

pub async fn insert(pool: &Pool, thread_id: i64, worker_id: Option<i64>, kind: &str, payload_json: &str, now: i64) -> Result<i64, DbError> {
    Ok(sqlx::query("INSERT INTO pending (thread_id, worker_id, kind, payload_json, created) VALUES (?, ?, ?, ?, ?)")
        .bind(thread_id)
        .bind(worker_id)
        .bind(kind)
        .bind(payload_json)
        .bind(now)
        .execute(pool)
        .await?
        .last_insert_rowid())
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<PendingRow>, DbError> {
    sqlx::query_as(pending_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn list_open(pool: &Pool) -> Result<Vec<PendingRow>, DbError> {
    sqlx::query_as(pending_select!("WHERE answered IS NULL ORDER BY id")).fetch_all(pool).await
}

pub async fn list_open_for_thread(pool: &Pool, thread_id: i64) -> Result<Vec<PendingRow>, DbError> {
    sqlx::query_as(pending_select!("WHERE thread_id = ? AND answered IS NULL ORDER BY id")).bind(thread_id).fetch_all(pool).await
}

pub async fn count_open_for_thread(pool: &Pool, thread_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM pending WHERE thread_id = ? AND answered IS NULL").bind(thread_id).fetch_one(pool).await
}

pub async fn set_hook_lost(pool: &Pool, id: i64, lost: bool) -> Result<(), DbError> {
    sqlx::query("UPDATE pending SET hook_lost = ? WHERE id = ? AND answered IS NULL").bind(lost).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_preface(pool: &Pool, id: i64, text: &str) -> Result<bool, DbError> {
    let r = sqlx::query("UPDATE pending SET payload_json = json_set(payload_json, '$.preface', ?) WHERE id = ? AND answered IS NULL").bind(text).bind(id).execute(pool).await?;
    Ok(r.rows_affected() > 0)
}

pub async fn answer(pool: &Pool, id: i64, answer_json: &str, session: &str, now: i64) -> Result<bool, DbError> {
    let r = sqlx::query("UPDATE pending SET answered = ?, answer_json = ?, answered_by_session = ? WHERE id = ? AND answered IS NULL")
        .bind(now)
        .bind(answer_json)
        .bind(session)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() == 1)
}
