use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow, PartialEq)]
pub struct CostRow {
    pub conversation: String,
    pub part: String,
    pub window_start: i64,
    pub account_pct: f64,
    pub eur: f64,
    pub models: String,
    pub version: f64,
    pub fetched_at: i64,
}

pub async fn load(pool: &Pool, kind: &str, since: i64) -> Result<Vec<CostRow>, DbError> {
    sqlx::query_as("SELECT conversation, part, window_start, account_pct, eur, models, version, fetched_at FROM ccflare_costs WHERE kind = ? AND window_start >= ?").bind(kind).bind(since).fetch_all(pool).await
}

pub async fn save(pool: &Pool, kind: &str, rows: &[CostRow]) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    for r in rows {
        sqlx::query("INSERT OR REPLACE INTO ccflare_costs (kind, conversation, part, window_start, account_pct, eur, models, version, fetched_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(kind)
            .bind(&r.conversation)
            .bind(&r.part)
            .bind(r.window_start)
            .bind(r.account_pct)
            .bind(r.eur)
            .bind(&r.models)
            .bind(r.version)
            .bind(r.fetched_at)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

pub async fn purge(pool: &Pool, kind: &str, before: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM ccflare_costs WHERE kind = ? AND window_start < ?").bind(kind).bind(before).execute(pool).await?;
    Ok(())
}
