use super::items::{ItemRow, item_select};
use super::{DbError, Pool};
use sqlx::SqliteConnection;

pub async fn replace(c: &mut SqliteConnection, item_id: i64, after: &[i64]) -> Result<(), DbError> {
    sqlx::query("DELETE FROM item_links WHERE item_id = ?").bind(item_id).execute(&mut *c).await?;
    for id in after {
        sqlx::query("INSERT OR IGNORE INTO item_links (item_id, after_id) VALUES (?, ?)").bind(item_id).bind(id).execute(&mut *c).await?;
    }
    Ok(())
}

/// The items `ids` names that still exist, in id order.
pub async fn rows(pool: &Pool, ids: &[i64]) -> Result<Vec<ItemRow>, DbError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids = serde_json::to_string(ids).unwrap_or_default();
    sqlx::query_as(item_select!("WHERE id IN (SELECT value FROM json_each(?)) ORDER BY id")).bind(ids).fetch_all(pool).await
}

/// The open items that come after `id`.
pub async fn open_dependents(pool: &Pool, id: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE state IN ('open', 'selected') AND id IN (SELECT item_id FROM item_links WHERE after_id = ?) ORDER BY id")).bind(id).fetch_all(pool).await
}

/// Every item a road map can hold: the open and lately ended tasks, both ends of each link, and the questions asked during a task.
pub async fn on_maps(pool: &Pool, ended_since: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!(
        "WHERE (owner = 'agent' AND kind IN ('later', 'check') AND (state IN ('open', 'selected') OR updated >= ?)) \
         OR id IN (SELECT item_id FROM item_links) OR id IN (SELECT after_id FROM item_links) OR during_item IS NOT NULL"
    ))
    .bind(ended_since)
    .fetch_all(pool)
    .await
}

/// A question asked while a task of its conversation runs hangs on that task.
pub async fn note_during(pool: &Pool, id: i64) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE items SET during_item = (SELECT t.id FROM items t WHERE t.thread_id = items.thread_id AND t.task_state = 'run' AND t.state = 'open' ORDER BY t.updated DESC, t.id DESC LIMIT 1) \
         WHERE id = ? AND kind = 'question'",
    )
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}
