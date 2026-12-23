use super::events::EventRow;
use super::{DbError, Pool};
use sqlx::{Sqlite, Transaction};

pub enum Appended {
    Stored(EventRow),
    Duplicate(EventRow),
    Ignored,
}

pub async fn claim(tx: &mut Transaction<'_, Sqlite>, thread_id: i64, ids: &[String], event_id: i64) -> Result<Option<i64>, DbError> {
    for id in ids {
        let r = sqlx::query("INSERT INTO message_client_ids (thread_id, client_id, event_id) VALUES (?, ?, ?) ON CONFLICT DO NOTHING").bind(thread_id).bind(id).bind(event_id).execute(&mut **tx).await?;
        if r.rows_affected() == 0 {
            return sqlx::query_scalar("SELECT event_id FROM message_client_ids WHERE thread_id = ? AND client_id = ?").bind(thread_id).bind(id).fetch_optional(&mut **tx).await;
        }
    }
    Ok(None)
}

pub async fn event_of(pool: &Pool, thread_id: i64, client_id: &str) -> Result<Option<EventRow>, DbError> {
    sqlx::query_as("SELECT e.id, e.thread_id, e.seq, e.ts, e.kind, e.role, e.body_json, e.internal, e.source_uuid FROM message_client_ids m JOIN events e ON e.id = m.event_id WHERE m.thread_id = ? AND m.client_id = ?")
        .bind(thread_id)
        .bind(client_id)
        .fetch_optional(pool)
        .await
}

pub async fn held_of(pool: &Pool, thread_id: i64, client_id: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM held_messages WHERE thread_id = ? AND client_id = ?").bind(thread_id).bind(client_id).fetch_optional(pool).await
}
