use super::events::EventRow;
use super::{DbError, Pool};

pub async fn event_of(pool: &Pool, thread_id: i64, client_id: &str) -> Result<Option<EventRow>, DbError> {
    sqlx::query_as("SELECT id, thread_id, seq, ts, kind, role, body_json, internal, source_uuid FROM events WHERE thread_id = ? AND client_id = ?")
        .bind(thread_id)
        .bind(client_id)
        .fetch_optional(pool)
        .await
}

pub async fn set(pool: &Pool, event_id: i64, client_id: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE events SET client_id = ? WHERE id = ?").bind(client_id).bind(event_id).execute(pool).await?;
    Ok(())
}
