use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, PartialEq, FromRow)]
pub struct ConvRow {
    pub topic_id: i64,
    pub thread_id: i64,
    pub session_id: String,
    pub conv: Option<String>,
    pub created: i64,
}

#[derive(Clone, Debug, PartialEq, FromRow)]
pub struct MessageRow {
    pub mid: String,
    pub card_id: Option<i64>,
    pub topic_item_id: Option<i64>,
    pub decided: Option<String>,
    pub send_topic_id: Option<i64>,
    pub forwarded_event_id: Option<i64>,
    pub processed: bool,
    pub advice: Option<String>,
    pub send_thread_id: Option<i64>,
    pub created: i64,
    pub updated: i64,
}

const CONV: &str = "SELECT topic_id, thread_id, session_id, conv, created FROM laposte_convs";
const MESSAGE: &str = "SELECT mid, card_id, topic_item_id, decided, send_topic_id, forwarded_event_id, processed, advice, send_thread_id, created, updated FROM laposte_messages";

pub async fn conv_of_topic(pool: &Pool, topic_id: i64) -> Result<Option<ConvRow>, DbError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{CONV} WHERE topic_id = ?"))).bind(topic_id).fetch_optional(pool).await
}

pub async fn topic_of_conv(pool: &Pool, conv: &str) -> Result<Option<ConvRow>, DbError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{CONV} WHERE conv = ?"))).bind(conv).fetch_optional(pool).await
}

pub async fn insert_conv(pool: &Pool, topic_id: i64, thread_id: i64, session_id: &str, now: i64) -> Result<ConvRow, DbError> {
    sqlx::query("INSERT OR IGNORE INTO laposte_convs (topic_id, thread_id, session_id, created) VALUES (?, ?, ?, ?)").bind(topic_id).bind(thread_id).bind(session_id).bind(now).execute(pool).await?;
    conv_of_topic(pool, topic_id).await?.ok_or(DbError::RowNotFound)
}

pub async fn set_conv(pool: &Pool, topic_id: i64, conv: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE laposte_convs SET conv = ? WHERE topic_id = ?").bind(conv).bind(topic_id).execute(pool).await?;
    Ok(())
}

/// Tool results that printed a La Poste receipt starting `n° <prefix>`, oldest first: (topic, output).
pub async fn receipts(pool: &Pool, prefix: &str) -> Result<Vec<(i64, String)>, DbError> {
    sqlx::query_as("SELECT t.topic_id, e.body_json FROM events e JOIN threads t ON t.id = e.thread_id WHERE e.kind = 'tool_result' AND instr(e.body_json, ?) > 0 ORDER BY e.id LIMIT 20")
        .bind(format!("n° {prefix}"))
        .fetch_all(pool)
        .await
}

pub async fn message(pool: &Pool, mid: &str) -> Result<Option<MessageRow>, DbError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{MESSAGE} WHERE mid = ?"))).bind(mid).fetch_optional(pool).await
}

pub async fn message_of_item(pool: &Pool, item_id: i64) -> Result<Option<MessageRow>, DbError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{MESSAGE} WHERE card_id = ?1 OR topic_item_id = ?1"))).bind(item_id).fetch_optional(pool).await
}

pub async fn ensure_message(pool: &Pool, mid: &str, now: i64) -> Result<MessageRow, DbError> {
    sqlx::query("INSERT OR IGNORE INTO laposte_messages (mid, created, updated) VALUES (?, ?, ?)").bind(mid).bind(now).bind(now).execute(pool).await?;
    message(pool, mid).await?.ok_or(DbError::RowNotFound)
}

pub async fn open_cards(pool: &Pool) -> Result<Vec<MessageRow>, DbError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{MESSAGE} WHERE decided IS NULL AND card_id IN (SELECT id FROM items WHERE state = 'open')"))).fetch_all(pool).await
}

pub async fn open_cards_any(pool: &Pool) -> Result<Vec<MessageRow>, DbError> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{MESSAGE} WHERE card_id IN (SELECT id FROM items WHERE state = 'open')"))).fetch_all(pool).await
}

pub async fn set_card(pool: &Pool, mid: &str, card_id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE laposte_messages SET card_id = ?, updated = ? WHERE mid = ?").bind(card_id).bind(now).bind(mid).execute(pool).await?;
    Ok(())
}

pub async fn set_topic_item(pool: &Pool, mid: &str, item_id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE laposte_messages SET topic_item_id = ?, updated = ? WHERE mid = ?").bind(item_id).bind(now).bind(mid).execute(pool).await?;
    Ok(())
}

pub async fn decide(pool: &Pool, mid: &str, decided: Option<&str>, send_topic_id: Option<i64>, send_thread_id: Option<i64>, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE laposte_messages SET decided = ?, send_topic_id = ?, send_thread_id = ?, updated = ? WHERE mid = ?")
        .bind(decided)
        .bind(send_topic_id)
        .bind(send_thread_id)
        .bind(now)
        .bind(mid)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_advice(pool: &Pool, mid: &str, advice: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE laposte_messages SET advice = ?, updated = ? WHERE mid = ?").bind(advice).bind(now).bind(mid).execute(pool).await?;
    Ok(())
}

/// Claims the forward of a message once; false when it was already forwarded.
pub async fn claim_forward(pool: &Pool, mid: &str, now: i64) -> Result<bool, DbError> {
    Ok(sqlx::query("UPDATE laposte_messages SET forwarded_event_id = 0, updated = ? WHERE mid = ? AND forwarded_event_id IS NULL").bind(now).bind(mid).execute(pool).await?.rows_affected() == 1)
}

pub async fn set_forwarded(pool: &Pool, mid: &str, event_id: Option<i64>, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE laposte_messages SET forwarded_event_id = ?, updated = ? WHERE mid = ?").bind(event_id).bind(now).bind(mid).execute(pool).await?;
    Ok(())
}

pub async fn set_processed(pool: &Pool, mid: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE laposte_messages SET processed = 1, updated = ? WHERE mid = ?").bind(now).bind(mid).execute(pool).await?;
    Ok(())
}

pub async fn senders_of_events(pool: &Pool, event_ids: &[i64]) -> Result<Vec<(i64, Option<String>, Option<String>)>, DbError> {
    let marks = vec!["?"; event_ids.len()].join(",");
    let sql = format!(
        "SELECT m.forwarded_event_id, COALESCE(json_extract(t.body, '$.from.person'), json_extract(c.body, '$.from.person')), COALESCE(json_extract(t.body, '$.header'), json_extract(c.body, '$.header')) FROM laposte_messages m LEFT JOIN items t ON t.id = m.topic_item_id LEFT JOIN items c ON c.id = m.card_id WHERE m.forwarded_event_id IN ({marks})"
    );
    event_ids.iter().fold(sqlx::query_as(sqlx::AssertSqlSafe(sql)), |q, id| q.bind(id)).fetch_all(pool).await
}
