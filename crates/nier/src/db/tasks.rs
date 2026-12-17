use super::{DbError, Pool};
use sqlx::{FromRow, SqliteConnection};

#[derive(Clone, Debug, FromRow)]
pub struct TaskRow {
    pub num: i64,
    pub text: String,
    pub state: String,
    pub progress: Option<i64>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TaskPatch {
    pub state: Option<String>,
    pub text: Option<String>,
    pub progress: Option<Option<i64>>,
    pub note: Option<Option<String>>,
}

macro_rules! task_select {
    ($tail:literal) => {
        concat!("SELECT num, text, state, progress, note FROM thread_tasks ", $tail)
    };
}

pub async fn insert_in(c: &mut SqliteConnection, thread_id: i64, text: &str, state: &str, progress: Option<i64>, note: Option<&str>, created_by: Option<&str>, now: i64) -> Result<i64, DbError> {
    let done_at = (state == "done").then_some(now);
    sqlx::query_scalar(
        "INSERT INTO thread_tasks (thread_id, num, text, state, progress, note, created_by, created, updated, done_at)
         SELECT ?1, COALESCE(MAX(num), 0) + 1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8 FROM thread_tasks WHERE thread_id = ?1
         RETURNING num",
    )
    .bind(thread_id)
    .bind(text)
    .bind(state)
    .bind(progress)
    .bind(note)
    .bind(created_by)
    .bind(now)
    .bind(done_at)
    .fetch_one(&mut *c)
    .await
}

pub async fn get_in(c: &mut SqliteConnection, thread_id: i64, num: i64) -> Result<Option<TaskRow>, DbError> {
    sqlx::query_as(task_select!("WHERE thread_id = ? AND num = ?")).bind(thread_id).bind(num).fetch_optional(&mut *c).await
}

pub async fn list(pool: &Pool, thread_id: i64) -> Result<Vec<TaskRow>, DbError> {
    sqlx::query_as(task_select!("WHERE thread_id = ? AND state <> 'removed' ORDER BY num")).bind(thread_id).fetch_all(pool).await
}

pub async fn list_open(pool: &Pool, thread_id: i64) -> Result<Vec<TaskRow>, DbError> {
    sqlx::query_as(task_select!("WHERE thread_id = ? AND state IN ('todo', 'run') ORDER BY num")).bind(thread_id).fetch_all(pool).await
}

pub async fn find_open_by_text_in(c: &mut SqliteConnection, thread_id: i64, text: &str, exclude: &[i64]) -> Result<Option<TaskRow>, DbError> {
    let taken = format!("[{}]", exclude.iter().map(i64::to_string).collect::<Vec<_>>().join(","));
    sqlx::query_as(task_select!("WHERE thread_id = ? AND text = ? AND state IN ('todo', 'run') AND num NOT IN (SELECT value FROM json_each(?)) ORDER BY num LIMIT 1")).bind(thread_id).bind(text).bind(taken).fetch_optional(&mut *c).await
}

pub async fn update_in(c: &mut SqliteConnection, thread_id: i64, num: i64, patch: &TaskPatch, now: i64) -> Result<(), DbError> {
    let Some(old) = get_in(c, thread_id, num).await? else { return Ok(()) };
    let state = patch.state.clone().unwrap_or(old.state.clone());
    let text = patch.text.clone().unwrap_or(old.text);
    let progress = patch.progress.unwrap_or(old.progress);
    let note = patch.note.clone().unwrap_or(old.note);
    sqlx::query(
        "UPDATE thread_tasks SET state = ?, text = ?, progress = ?, note = ?, updated = ?,
         done_at = CASE WHEN ? = 'done' THEN COALESCE(done_at, ?) ELSE NULL END
         WHERE thread_id = ? AND num = ?",
    )
    .bind(&state)
    .bind(text)
    .bind(progress)
    .bind(note)
    .bind(now)
    .bind(&state)
    .bind(now)
    .bind(thread_id)
    .bind(num)
    .execute(&mut *c)
    .await?;
    Ok(())
}

pub async fn link_in(c: &mut SqliteConnection, thread_id: i64, session_id: &str, local_id: &str, num: i64) -> Result<(), DbError> {
    sqlx::query("INSERT OR REPLACE INTO thread_task_links (thread_id, session_id, local_id, num) VALUES (?, ?, ?, ?)").bind(thread_id).bind(session_id).bind(local_id).bind(num).execute(&mut *c).await?;
    Ok(())
}

pub async fn linked(pool: &Pool, thread_id: i64, session_id: &str, local_id: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT num FROM thread_task_links WHERE thread_id = ? AND session_id = ? AND local_id = ?").bind(thread_id).bind(session_id).bind(local_id).fetch_optional(pool).await
}

pub async fn mark_step(pool: &Pool, tool_use_id: &str, thread_id: i64, now: i64) -> Result<bool, DbError> {
    let done = sqlx::query("INSERT OR IGNORE INTO thread_task_steps (tool_use_id, thread_id, applied) VALUES (?, ?, ?)").bind(tool_use_id).bind(thread_id).bind(now).execute(pool).await?;
    Ok(done.rows_affected() == 1)
}

pub async fn has_steps(pool: &Pool, thread_id: i64) -> Result<bool, DbError> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM thread_task_steps WHERE thread_id = ?").bind(thread_id).fetch_one(pool).await?;
    Ok(n > 0)
}

pub async fn remove_rewound(pool: &Pool, thread_id: i64, now: i64) -> Result<u64, DbError> {
    let done = sqlx::query(
        "UPDATE thread_tasks SET state = 'removed', updated = ? WHERE thread_id = ? AND state <> 'removed' AND created_by IN
         (SELECT json_extract(body_json, '$.id') FROM events WHERE thread_id = ? AND kind = 'tool_call' AND rewound_at IS NOT NULL)",
    )
    .bind(now)
    .bind(thread_id)
    .bind(thread_id)
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

pub async fn threads_without_marker(pool: &Pool, marker_like: &str) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM threads WHERE 'backfill2:' || id NOT IN (SELECT tool_use_id FROM thread_task_steps WHERE tool_use_id LIKE ?) ORDER BY id").bind(marker_like).fetch_all(pool).await
}

pub async fn step_links_in(c: &mut SqliteConnection, thread_id: i64, session_id: &str) -> Result<Vec<(i64, i64)>, DbError> {
    sqlx::query_as("SELECT CAST(substr(local_id, 6) AS INTEGER), num FROM thread_task_links WHERE thread_id = ? AND session_id = ? AND local_id LIKE 'step:%' ORDER BY 1").bind(thread_id).bind(session_id).fetch_all(&mut *c).await
}

pub async fn clear_step_links_in(c: &mut SqliteConnection, thread_id: i64, session_id: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM thread_task_links WHERE thread_id = ? AND session_id = ? AND local_id LIKE 'step:%'").bind(thread_id).bind(session_id).execute(&mut *c).await?;
    Ok(())
}

pub async fn insert(pool: &Pool, thread_id: i64, text: &str, state: &str, progress: Option<i64>, note: Option<&str>, created_by: Option<&str>, now: i64) -> Result<i64, DbError> {
    let mut c = pool.acquire().await?;
    insert_in(&mut c, thread_id, text, state, progress, note, created_by, now).await
}

pub async fn get(pool: &Pool, thread_id: i64, num: i64) -> Result<Option<TaskRow>, DbError> {
    let mut c = pool.acquire().await?;
    get_in(&mut c, thread_id, num).await
}

pub async fn find_open_by_text(pool: &Pool, thread_id: i64, text: &str, exclude: &[i64]) -> Result<Option<TaskRow>, DbError> {
    let mut c = pool.acquire().await?;
    find_open_by_text_in(&mut c, thread_id, text, exclude).await
}

pub async fn update(pool: &Pool, thread_id: i64, num: i64, patch: &TaskPatch, now: i64) -> Result<(), DbError> {
    let mut c = pool.acquire().await?;
    update_in(&mut c, thread_id, num, patch, now).await
}

pub async fn link(pool: &Pool, thread_id: i64, session_id: &str, local_id: &str, num: i64) -> Result<(), DbError> {
    let mut c = pool.acquire().await?;
    link_in(&mut c, thread_id, session_id, local_id, num).await
}
