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

pub async fn append_ids(pool: &Pool, e: &super::events::NewEvent<'_>, client_ids: &[String]) -> Result<Appended, DbError> {
    let mut tx = super::begin_write(pool).await?;
    let result = sqlx::query(
        "INSERT OR IGNORE INTO events (thread_id, seq, ts, kind, role, body_json, internal, source_uuid)
         SELECT ?1, COALESCE(MAX(seq), 0) + 1, ?2, ?3, ?4, ?5, ?6, ?7 FROM events WHERE thread_id = ?1",
    )
    .bind(e.thread_id)
    .bind(e.ts)
    .bind(e.kind)
    .bind(e.role)
    .bind(e.body_json)
    .bind(e.internal)
    .bind(e.source_uuid)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        tx.rollback().await?;
        return Ok(Appended::Ignored);
    }
    let id = result.last_insert_rowid();
    if let Some(existing) = claim(&mut tx, e.thread_id, client_ids, id).await? {
        tx.rollback().await?;
        return Ok(super::events::get(pool, existing).await?.map_or(Appended::Ignored, Appended::Duplicate));
    }
    if let Some(text) = e.fts_text {
        sqlx::query("INSERT INTO events_fts (rowid, text, thread_id, topic_id) VALUES (?, ?, ?, ?)")
            .bind(id)
            .bind(text)
            .bind(e.thread_id)
            .bind(e.topic_id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE topics SET updated = ? WHERE id = ?").bind(e.ts).bind(e.topic_id).execute(&mut *tx).await?;
    let row = sqlx::query_as("SELECT id, thread_id, seq, ts, kind, role, body_json, internal, source_uuid FROM events WHERE id = ?").bind(id).fetch_optional(&mut *tx).await?;
    tx.commit().await?;
    Ok(row.map_or(Appended::Ignored, Appended::Stored))
}
