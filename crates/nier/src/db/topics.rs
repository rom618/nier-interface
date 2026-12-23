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
    pub perm_mode: String,
    pub created: i64,
    pub updated: i64,
    pub goal: Option<String>,
    pub notes: Option<String>,
    pub doc_page: Option<String>,
    pub private: bool,
    pub default_engine: String,
}

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct FolderRow {
    pub id: i64,
    pub topic_id: i64,
    pub path: String,
    pub kind: String,
    pub moved_at: Option<i64>,
}

#[derive(Clone, Debug, FromRow)]
pub struct ItemCounts {
    pub open: i64,
    pub blocking: i64,
    pub stale: i64,
}

#[derive(Clone, Debug, FromRow)]
pub struct TodoItem {
    pub id: i64,
    pub short: String,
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
    pub archived: bool,
    pub engine: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

macro_rules! topic_select {
    ($tail:literal) => {
        concat!("SELECT id, name, kind, state, folder, perm_mode, created, updated, goal, notes, doc_page, private, default_engine FROM topics ", $tail)
    };
}

macro_rules! thread_select {
    ($tail:literal) => {
        concat!("SELECT id, topic_id, parent_thread_id, title, state, depth, created, archived, engine, model, effort FROM threads ", $tail)
    };
}

pub async fn insert_topic(pool: &Pool, name: &str, kind: &str, folder: &str, perm_mode: &str, default_engine: &str, now: i64) -> Result<TopicRow, DbError> {
    let mut tx = super::begin_write(pool).await?;
    let id = sqlx::query("INSERT INTO topics (name, kind, folder, perm_mode, default_engine, created, updated) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(name)
        .bind(kind)
        .bind(folder)
        .bind(perm_mode)
        .bind(default_engine)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
    sqlx::query("INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'current')").bind(id).bind(folder).execute(&mut *tx).await?;
    tx.commit().await?;
    get_topic(pool, id).await?.ok_or(DbError::RowNotFound)
}

pub async fn create_in(pool: &Pool, name: &str, kind: &str, topics_dir: &std::path::Path, perm_mode: &str, default_engine: &str, now: i64) -> Result<TopicRow, DbError> {
    let mut tx = super::begin_write(pool).await?;
    let id = sqlx::query("INSERT INTO topics (name, kind, folder, perm_mode, default_engine, created, updated) VALUES (?, ?, '', ?, ?, ?, ?)")
        .bind(name)
        .bind(kind)
        .bind(perm_mode)
        .bind(default_engine)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
    let folder = topics_dir.join(id.to_string()).to_string_lossy().into_owned();
    sqlx::query("UPDATE topics SET folder = ? WHERE id = ?").bind(&folder).bind(id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'current')").bind(id).bind(&folder).execute(&mut *tx).await?;
    tx.commit().await?;
    get_topic(pool, id).await?.ok_or(DbError::RowNotFound)
}

pub async fn set_info(pool: &Pool, id: i64, goal: Option<&str>, notes: Option<&str>, doc_page: Option<&str>, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET goal = ?, notes = ?, doc_page = ?, updated = ? WHERE id = ?").bind(goal).bind(notes).bind(doc_page).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_folder(pool: &Pool, id: i64, path: &str, now: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    set_folder_in(&mut tx, id, path, now).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn set_folder_in(tx: &mut sqlx::SqliteConnection, id: i64, path: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topic_folders SET kind = 'legacy', moved_at = ? WHERE topic_id = ? AND kind = 'current' AND path <> ?").bind(now).bind(id).bind(path).execute(&mut *tx).await?;
    let updated = sqlx::query("UPDATE topic_folders SET kind = 'current', moved_at = NULL WHERE path = ? AND topic_id = ?").bind(path).bind(id).execute(&mut *tx).await?.rows_affected();
    if updated == 0 {
        sqlx::query("INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'current')").bind(id).bind(path).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE topics SET folder = ?, updated = ? WHERE id = ?").bind(path).bind(now).bind(id).execute(&mut *tx).await?;
    Ok(())
}

pub async fn folders_of(pool: &Pool, topic_id: i64) -> Result<Vec<FolderRow>, DbError> {
    sqlx::query_as("SELECT id, topic_id, path, kind, moved_at FROM topic_folders WHERE topic_id = ? ORDER BY id").bind(topic_id).fetch_all(pool).await
}

#[derive(Clone, Copy, Debug, Serialize, FromRow, ToSchema, PartialEq)]
pub struct MovedTo {
    pub topic_id: i64,
    pub thread_id: i64,
}

pub async fn moved_to(pool: &Pool, topic_id: i64) -> Result<Option<MovedTo>, DbError> {
    sqlx::query_as("SELECT th.topic_id, th.id AS thread_id FROM topics t JOIN threads th ON th.id = t.moved_to_thread WHERE t.id = ?").bind(topic_id).fetch_optional(pool).await
}

pub async fn set_moved_to(pool: &Pool, topic_id: i64, thread_id: Option<i64>) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET moved_to_thread = ? WHERE id = ?").bind(thread_id).bind(topic_id).execute(pool).await?;
    Ok(())
}

pub async fn insert_folder(pool: &Pool, topic_id: i64, path: &str, kind: &str, moved_at: Option<i64>) -> Result<(), DbError> {
    sqlx::query("INSERT INTO topic_folders (topic_id, path, kind, moved_at) VALUES (?, ?, ?, ?)").bind(topic_id).bind(path).bind(kind).bind(moved_at).execute(pool).await?;
    Ok(())
}

pub async fn topic_by_folder_prefix(pool: &Pool, path: &str) -> Result<Option<TopicRow>, DbError> {
    let id: Option<i64> = sqlx::query_scalar(
        "SELECT topic_id FROM topic_folders WHERE ?1 = path OR substr(?1, 1, length(path) + 1) = path || '/' ORDER BY length(path) DESC LIMIT 1",
    )
    .bind(path)
    .fetch_optional(pool)
    .await?;
    match id {
        Some(id) => get_topic(pool, id).await,
        None => Ok(None),
    }
}

pub const LAST_LINE_SQL: &str = "SELECT json_extract(body_json, '$.text') FROM events WHERE id = (SELECT MAX((SELECT MAX(e.id) FROM events e WHERE e.thread_id = t.id AND e.transcript_id IS NULL AND e.internal = 0 AND e.rewound_at IS NULL AND e.kind IN ('user_text', 'assistant_text', 'button'))) FROM threads t WHERE t.topic_id = ?)";
pub const THREAD_ACTIVITY_SQL: &str = "SELECT id, ts FROM (SELECT t.id AS id, (SELECT MAX(e.ts) FROM events e WHERE e.thread_id = t.id AND e.internal = 0 AND e.kind IN ('user_text', 'assistant_text', 'button')) AS ts FROM threads t WHERE t.topic_id = ?) WHERE ts IS NOT NULL ORDER BY id";
pub const LAST_VISIBLE_SQL: &str = "SELECT MAX((SELECT MAX(e.ts) FROM events e WHERE e.thread_id = t.id AND e.internal = 0 AND e.kind IN ('user_text', 'assistant_text', 'button'))) FROM threads t WHERE t.topic_id = ?";

pub async fn last_visible_activity(pool: &Pool, topic_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar(LAST_VISIBLE_SQL).bind(topic_id).fetch_one(pool).await
}

pub async fn thread_activity(pool: &Pool, topic_id: i64) -> Result<Vec<(i64, i64)>, DbError> {
    sqlx::query_as(THREAD_ACTIVITY_SQL).bind(topic_id).fetch_all(pool).await
}

pub async fn item_counts(pool: &Pool, topic_id: i64, stale_before: i64, last_activity: Option<i64>) -> Result<ItemCounts, DbError> {
    sqlx::query_as(
        "SELECT count(*) AS open, COALESCE(SUM(blocking), 0) AS blocking,
                COALESCE(SUM(CASE WHEN blocking = 0 AND created < ?2 AND created > ?3 THEN 1 ELSE 0 END), 0) AS stale
         FROM items WHERE topic_id = ?1 AND state = 'open' AND owner = 'person'",
    )
    .bind(topic_id)
    .bind(stale_before)
    .bind(last_activity.unwrap_or(0))
    .fetch_one(pool)
    .await
}

pub async fn open_todo_items(pool: &Pool, topic_id: i64, limit: i64) -> Result<Vec<TodoItem>, DbError> {
    sqlx::query_as("SELECT id, CASE owner WHEN 'agent' THEN short || ' (your own to-do)' ELSE short END AS short FROM items WHERE topic_id = ? AND state = 'open' AND kind IN ('later', 'check') AND laposte_mid IS NULL ORDER BY id LIMIT ?").bind(topic_id).bind(limit).fetch_all(pool).await
}

pub async fn open_todo_total(pool: &Pool, topic_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM items WHERE topic_id = ? AND state = 'open' AND kind IN ('later', 'check') AND laposte_mid IS NULL").bind(topic_id).fetch_one(pool).await
}

pub async fn get_topic(pool: &Pool, id: i64) -> Result<Option<TopicRow>, DbError> {
    sqlx::query_as(topic_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn get_topic_by_name(pool: &Pool, name: &str) -> Result<Option<TopicRow>, DbError> {
    sqlx::query_as(topic_select!("WHERE name = ?")).bind(name).fetch_optional(pool).await
}

pub async fn general_topic(pool: &Pool) -> Result<Option<TopicRow>, DbError> {
    sqlx::query_as(topic_select!("WHERE kind = 'general' OR name IN ('General', '_unfiled') ORDER BY kind = 'general' DESC, name = 'General' DESC, id LIMIT 1")).fetch_optional(pool).await
}

pub async fn chat_topic(pool: &Pool) -> Result<Option<TopicRow>, DbError> {
    sqlx::query_as(topic_select!("WHERE kind = 'chat' ORDER BY id LIMIT 1")).fetch_optional(pool).await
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

pub async fn insert_thread(pool: &Pool, topic_id: i64, parent: Option<i64>, title: &str, depth: i64, engine: &str, now: i64) -> Result<ThreadRow, DbError> {
    let id = sqlx::query("INSERT INTO threads (topic_id, parent_thread_id, title, depth, engine, created) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(topic_id)
        .bind(parent)
        .bind(title)
        .bind(depth)
        .bind(engine)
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
    sqlx::query_scalar(LAST_LINE_SQL).bind(topic_id).fetch_optional(pool).await.map(|o| o.flatten())
}

pub async fn set_perm_mode(pool: &Pool, id: i64, mode: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET perm_mode = ?, updated = ? WHERE id = ?").bind(mode).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_thread_engine(pool: &Pool, thread_id: i64, engine: &str, now: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    let topic_id: i64 = sqlx::query_scalar("UPDATE threads SET engine = ? WHERE id = ? RETURNING topic_id").bind(engine).bind(thread_id).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE topics SET updated = ? WHERE id = ?").bind(now).bind(topic_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn set_topic_default_engine(pool: &Pool, topic_id: i64, engine: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE topics SET default_engine = ?, updated = ? WHERE id = ?").bind(engine).bind(now).bind(topic_id).execute(pool).await?;
    Ok(())
}

pub async fn move_thread(pool: &Pool, thread_id: i64, to_topic: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    sqlx::query("UPDATE threads SET topic_id = ?, parent_thread_id = NULL, depth = 0 WHERE id = ?").bind(to_topic).bind(thread_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE events_fts SET topic_id = ? WHERE thread_id = ?").bind(to_topic).bind(thread_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE items SET topic_id = ? WHERE thread_id = ?").bind(to_topic).bind(thread_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE transcripts SET topic_id = ? WHERE thread_id = ?").bind(to_topic).bind(thread_id).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn set_thread_archived(pool: &Pool, thread_id: i64, archived: bool) -> Result<(), DbError> {
    sqlx::query("UPDATE threads SET archived = ? WHERE id = ?").bind(archived).bind(thread_id).execute(pool).await?;
    Ok(())
}

pub async fn set_thread_title(pool: &Pool, thread_id: i64, title: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE threads SET title = ? WHERE id = ?").bind(title).bind(thread_id).execute(pool).await?;
    Ok(())
}

pub async fn set_thread_model(pool: &Pool, thread_id: i64, model: Option<&str>) -> Result<(), DbError> {
    sqlx::query("UPDATE threads SET model = ? WHERE id = ?").bind(model).bind(thread_id).execute(pool).await?;
    Ok(())
}

pub async fn set_thread_effort(pool: &Pool, thread_id: i64, effort: Option<&str>) -> Result<(), DbError> {
    sqlx::query("UPDATE threads SET effort = ? WHERE id = ?").bind(effort).bind(thread_id).execute(pool).await?;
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
