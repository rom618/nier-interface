use super::{DbError, Pool};
use serde::Serialize;
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct TopicRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub state: String,
    pub folder: String,
    pub engine: String,
    pub perm_mode: String,
    pub created: i64,
    pub updated: i64,
    pub model: Option<String>,
}

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct ThreadRow {
    pub id: i64,
    pub topic_id: i64,
    pub parent_thread_id: Option<i64>,
    pub title: String,
    pub state: String,
    pub depth: i64,
    pub created: i64,
}

macro_rules! topic_select {
    ($tail:literal) => {
        concat!("SELECT id, name, kind, state, folder, engine, perm_mode, created, updated, model FROM topics ", $tail)
    };
}

macro_rules! thread_select {
    ($tail:literal) => {
        concat!("SELECT id, topic_id, parent_thread_id, title, state, depth, created FROM threads ", $tail)
    };
}

pub async fn insert_topic(pool: &Pool, name: &str, kind: &str, folder: &str, now: i64) -> Result<TopicRow, DbError> {
    let id = sqlx::query("INSERT INTO topics (name, kind, folder, created, updated) VALUES (?, ?, ?, ?, ?)")
        .bind(name)
        .bind(kind)
        .bind(folder)
        .bind(now)
        .bind(now)
        .execute(pool)
        .await?
        .last_insert_rowid();
    get_topic(pool, id).await?.ok_or(DbError::RowNotFound)
}

pub async fn get_topic(pool: &Pool, id: i64) -> Result<Option<TopicRow>, DbError> {
    sqlx::query_as(topic_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn get_topic_by_name(pool: &Pool, name: &str) -> Result<Option<TopicRow>, DbError> {
    sqlx::query_as(topic_select!("WHERE name = ?")).bind(name).fetch_optional(pool).await
}

pub async fn list_topics(pool: &Pool) -> Result<Vec<TopicRow>, DbError> {
    sqlx::query_as(topic_select!("ORDER BY updated DESC, id")).fetch_all(pool).await
}

pub async fn topic_exists_by_folder(pool: &Pool, folder: &str) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM topics WHERE folder = ?").bind(folder).fetch_one(pool).await? > 0)
}

pub async fn touch_topic(pool: &Pool, id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET updated = ? WHERE id = ?").bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_topic_state(pool: &Pool, id: i64, state: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET state = ?, updated = ? WHERE id = ?").bind(state).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn insert_thread(pool: &Pool, topic_id: i64, parent: Option<i64>, title: &str, depth: i64, now: i64) -> Result<ThreadRow, DbError> {
    let id = sqlx::query("INSERT INTO threads (topic_id, parent_thread_id, title, depth, created) VALUES (?, ?, ?, ?, ?)")
        .bind(topic_id)
        .bind(parent)
        .bind(title)
        .bind(depth)
        .bind(now)
        .execute(pool)
        .await?
        .last_insert_rowid();
    get_thread(pool, id).await?.ok_or(DbError::RowNotFound)
}

pub async fn get_thread(pool: &Pool, id: i64) -> Result<Option<ThreadRow>, DbError> {
    sqlx::query_as(thread_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn list_threads(pool: &Pool) -> Result<Vec<ThreadRow>, DbError> {
    sqlx::query_as(thread_select!("ORDER BY id")).fetch_all(pool).await
}

pub async fn threads_of_topic(pool: &Pool, topic_id: i64) -> Result<Vec<ThreadRow>, DbError> {
    sqlx::query_as(thread_select!("WHERE topic_id = ? ORDER BY id")).bind(topic_id).fetch_all(pool).await
}

pub async fn set_thread_state(pool: &Pool, id: i64, state: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE threads SET state = ? WHERE id = ?").bind(state).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn count_threads_not_done(pool: &Pool, topic_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM threads WHERE topic_id = ? AND state <> 'done'").bind(topic_id).fetch_one(pool).await
}

pub async fn last_line(pool: &Pool, topic_id: i64) -> Result<Option<String>, DbError> {
    sqlx::query_scalar(
        "SELECT json_extract(e.body_json, '$.text') FROM events e JOIN threads t ON t.id = e.thread_id
         WHERE t.topic_id = ? AND e.internal = 0 AND e.kind IN ('user_text', 'assistant_text', 'button')
         ORDER BY e.id DESC LIMIT 1",
    )
    .bind(topic_id)
    .fetch_optional(pool)
    .await
    .map(|o| o.flatten())
}

pub async fn set_perm_mode(pool: &Pool, id: i64, mode: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET perm_mode = ?, updated = ? WHERE id = ?").bind(mode).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_engine(pool: &Pool, id: i64, engine: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET engine = ?, updated = ? WHERE id = ?").bind(engine).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_model(pool: &Pool, id: i64, model: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET model = ? WHERE id = ?").bind(model).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_kind(pool: &Pool, id: i64, kind: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET kind = ?, updated = ? WHERE id = ?").bind(kind).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn rename(pool: &Pool, id: i64, name: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET name = ?, updated = ? WHERE id = ?").bind(name).bind(now).bind(id).execute(pool).await?;
    Ok(())
}
