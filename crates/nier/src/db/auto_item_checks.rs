use super::{DbError, Pool};

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Check {
    pub thread_id: i64,
    pub event_id: i64,
    pub reply: String,
    pub turn_started: i64,
}

pub async fn save(pool: &Pool, c: &Check) -> Result<(), DbError> {
    sqlx::query("INSERT OR REPLACE INTO auto_item_checks (thread_id, event_id, reply, turn_started) VALUES (?, ?, ?, ?)").bind(c.thread_id).bind(c.event_id).bind(&c.reply).bind(c.turn_started).execute(pool).await?;
    Ok(())
}

pub async fn done(pool: &Pool, thread_id: i64, event_id: i64) -> Result<(), DbError> {
    sqlx::query("DELETE FROM auto_item_checks WHERE thread_id = ? AND event_id = ?").bind(thread_id).bind(event_id).execute(pool).await?;
    Ok(())
}

pub async fn all(pool: &Pool) -> Result<Vec<Check>, DbError> {
    sqlx::query_as("SELECT thread_id, event_id, reply, turn_started FROM auto_item_checks ORDER BY event_id").fetch_all(pool).await
}
