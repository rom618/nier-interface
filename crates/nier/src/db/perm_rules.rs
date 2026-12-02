use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow)]
pub struct PermRuleRow {
    pub id: i64,
    pub topic_id: i64,
    pub rule_json: String,
    pub created: i64,
}

pub async fn list(pool: &Pool, topic_id: i64) -> Result<Vec<PermRuleRow>, DbError> {
    sqlx::query_as("SELECT id, topic_id, rule_json, created FROM perm_rules WHERE topic_id = ? ORDER BY id").bind(topic_id).fetch_all(pool).await
}

pub async fn insert(pool: &Pool, topic_id: i64, rule_json: &str, now: i64) -> Result<bool, DbError> {
    let r = sqlx::query("INSERT INTO perm_rules (topic_id, rule_json, created) SELECT ?1, ?2, ?3 WHERE NOT EXISTS (SELECT 1 FROM perm_rules WHERE topic_id = ?1 AND rule_json = ?2)")
        .bind(topic_id)
        .bind(rule_json)
        .bind(now)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn delete(pool: &Pool, topic_id: i64, id: i64) -> Result<bool, DbError> {
    let r = sqlx::query("DELETE FROM perm_rules WHERE id = ? AND topic_id = ?").bind(id).bind(topic_id).execute(pool).await?;
    Ok(r.rows_affected() == 1)
}
