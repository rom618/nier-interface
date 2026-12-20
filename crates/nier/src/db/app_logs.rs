use super::{DbError, Pool};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: i64,
    pub at: i64,
    pub level: String,
    pub component: String,
    pub ids: String,
    pub msg: String,
    pub fields: String,
}

pub async fn insert_batch(pool: &Pool, rows: &[Row]) -> Result<(), DbError> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut tx = super::begin_write(pool).await?;
    for r in rows {
        sqlx::query("INSERT INTO app_logs (at, level, component, ids, msg, fields) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(r.at)
            .bind(&r.level)
            .bind(&r.component)
            .bind(&r.ids)
            .bind(&r.msg)
            .bind(&r.fields)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

pub async fn after(pool: &Pool, cursor: i64, limit: i64) -> Result<Vec<Row>, DbError> {
    let rows: Vec<(i64, i64, String, String, String, String, String)> =
        sqlx::query_as("SELECT id, at, level, component, ids, msg, fields FROM app_logs WHERE id > ? ORDER BY id LIMIT ?").bind(cursor).bind(limit).fetch_all(pool).await?;
    Ok(rows.into_iter().map(|(id, at, level, component, ids, msg, fields)| Row { id, at, level, component, ids, msg, fields }).collect())
}

pub async fn state(pool: &Pool) -> Result<(String, i64), DbError> {
    sqlx::query_as("SELECT stream, shipped_upto FROM app_log_state WHERE id = 1").fetch_one(pool).await
}

pub async fn set_shipped(pool: &Pool, upto: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE app_log_state SET shipped_upto = ? WHERE id = 1 AND shipped_upto < ?").bind(upto).bind(upto).execute(pool).await?;
    Ok(())
}

pub async fn count(pool: &Pool) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM app_logs").fetch_one(pool).await
}

pub async fn unshipped_older_than(pool: &Pool, cutoff: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM app_logs WHERE at < ? AND id > (SELECT shipped_upto FROM app_log_state WHERE id = 1)").bind(cutoff).fetch_one(pool).await
}

pub async fn delete_older_than(pool: &Pool, cutoff: i64, chunk: i64) -> Result<u64, DbError> {
    let r = sqlx::query("DELETE FROM app_logs WHERE id IN (SELECT id FROM app_logs WHERE at < ? ORDER BY id LIMIT ?)").bind(cutoff).bind(chunk).execute(pool).await?;
    Ok(r.rows_affected())
}
