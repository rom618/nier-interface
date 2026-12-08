use super::{DbError, Pool};

pub async fn all(pool: &Pool) -> Result<Vec<(i64, Option<i64>, bool)>, DbError> {
    sqlx::query_as("SELECT slot, topic_id, pinned FROM slots ORDER BY slot").fetch_all(pool).await
}

pub async fn assign_first_free(pool: &Pool, topic_id: i64) -> Result<Option<i64>, DbError> {
    let done = sqlx::query(
        "UPDATE slots SET topic_id = ?1 WHERE slot = (SELECT slot FROM slots WHERE topic_id IS NULL ORDER BY slot LIMIT 1)
         AND NOT EXISTS (SELECT 1 FROM slots WHERE topic_id = ?1)",
    )
    .bind(topic_id)
    .execute(pool)
    .await?;
    if done.rows_affected() == 0 {
        return Ok(None);
    }
    sqlx::query_scalar("SELECT slot FROM slots WHERE topic_id = ?").bind(topic_id).fetch_optional(pool).await
}

pub async fn replace(pool: &Pool, topics: &[Option<i64>]) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    sqlx::query("UPDATE slots SET topic_id = NULL").execute(&mut *tx).await?;
    for (i, t) in topics.iter().enumerate() {
        sqlx::query("UPDATE slots SET topic_id = ? WHERE slot = ?").bind(t).bind(i as i64 + 1).execute(&mut *tx).await?;
    }
    tx.commit().await
}

pub async fn set_pinned(pool: &Pool, slot: i64, pinned: bool) -> Result<bool, DbError> {
    Ok(sqlx::query("UPDATE slots SET pinned = ? WHERE slot = ?").bind(pinned).bind(slot).execute(pool).await?.rows_affected() == 1)
}

pub async fn clear_topic(pool: &Pool, topic_id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE slots SET topic_id = NULL, pinned = 0 WHERE topic_id = ? AND pinned = 0").bind(topic_id).execute(pool).await?;
    Ok(())
}

pub async fn hand_over(pool: &Pool, from: i64, to: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    hand_over_in(&mut tx, from, to).await?;
    tx.commit().await
}

pub async fn hand_over_in(tx: &mut sqlx::SqliteConnection, from: i64, to: i64) -> Result<(), DbError> {
    let has: Option<i64> = sqlx::query_scalar("SELECT slot FROM slots WHERE topic_id = ?").bind(to).fetch_optional(&mut *tx).await?;
    if has.is_some() {
        sqlx::query("UPDATE slots SET topic_id = NULL, pinned = 0 WHERE topic_id = ?").bind(from).execute(&mut *tx).await?;
    } else {
        sqlx::query("UPDATE slots SET topic_id = ? WHERE topic_id = ?").bind(to).bind(from).execute(&mut *tx).await?;
    }
    Ok(())
}
