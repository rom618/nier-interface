//! Tasks are items (kind `later`, owner `agent`); the `thread_task_*` tables map an engine's own numbering onto them.

use super::items::{ItemRow, item_select};
use super::{DbError, Pool, begin_write};
use sqlx::SqliteConnection;

pub struct TaskInsert<'a> {
    pub topic_id: i64,
    pub thread_id: Option<i64>,
    pub text: &'a str,
    pub short: &'a str,
    pub run: bool,
    pub progress: Option<i64>,
    pub note: Option<&'a str>,
    pub not_before: Option<i64>,
    pub after: &'a [i64],
    pub event_id: Option<i64>,
    pub origin: &'a str,
}

/// Every column a task write can change; `updated` moves with each.
pub struct TaskWrite {
    pub state: String,
    pub closed_line: Option<String>,
    pub closed_by: Option<String>,
    pub text: String,
    pub short: String,
    pub run: bool,
    pub progress: Option<i64>,
    pub note: Option<String>,
    pub not_before: Option<i64>,
    pub after: Vec<i64>,
}

fn state_word(run: bool) -> &'static str {
    if run { "run" } else { "todo" }
}

pub async fn insert(pool: &Pool, t: &TaskInsert<'_>, now: i64) -> Result<i64, DbError> {
    let mut tx = begin_write(pool).await?;
    let id = sqlx::query(
        "INSERT INTO items (kind, text, short, topic_id, thread_id, choices_json, owner, origin, task_state, progress, task_note, not_before, event_id, created, updated)
         VALUES ('later', ?, ?, ?, ?, '[{\"id\":\"done\",\"label\":\"Done\"}]', 'agent', ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(t.text)
    .bind(t.short)
    .bind(t.topic_id)
    .bind(t.thread_id)
    .bind(t.origin)
    .bind(state_word(t.run))
    .bind(t.progress)
    .bind(t.note)
    .bind(t.not_before)
    .bind(t.event_id)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    super::item_links::replace(&mut tx, id, t.after).await?;
    tx.commit().await?;
    Ok(id)
}

/// False when the task left the state `from` since it was read.
pub async fn write(pool: &Pool, id: i64, from: &str, w: &TaskWrite, now: i64) -> Result<bool, DbError> {
    let mut tx = begin_write(pool).await?;
    let old: Option<ItemRow> = sqlx::query_as(item_select!("WHERE id = ? AND state = ?")).bind(id).bind(from).fetch_optional(&mut *tx).await?;
    let Some(old) = old else { return Ok(false) };
    let same_wait = old.not_before == w.not_before && old.after() == w.after;
    sqlx::query(
        "UPDATE items SET state = ?, closed_line = ?, closed_by = ?, closed_fail = 0, text = ?, short = ?, task_state = ?, progress = ?, task_note = ?, \
         woken_at = CASE WHEN ? THEN woken_at ELSE NULL END, not_before = ?, updated = ? WHERE id = ?",
    )
    .bind(&w.state)
    .bind(&w.closed_line)
    .bind(&w.closed_by)
    .bind(&w.text)
    .bind(&w.short)
    .bind(state_word(w.run))
    .bind(w.progress)
    .bind(&w.note)
    .bind(same_wait)
    .bind(w.not_before)
    .bind(now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    super::item_links::replace(&mut tx, id, &w.after).await?;
    tx.commit().await?;
    Ok(true)
}

/// The checklist of a conversation: its tasks that were not dropped, oldest first.
pub async fn of_thread(pool: &Pool, thread_id: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE thread_id = ? AND owner = 'agent' AND kind IN ('later', 'check') AND state <> 'dismissed' ORDER BY id")).bind(thread_id).fetch_all(pool).await
}

/// The open tasks of a topic, oldest first.
pub async fn open_of_topic(pool: &Pool, topic_id: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE topic_id = ? AND owner = 'agent' AND kind IN ('later', 'check') AND state IN ('open', 'selected') AND laposte_mid IS NULL ORDER BY id")).bind(topic_id).fetch_all(pool).await
}

/// Dismisses the tasks of a conversation made by a part of it that was rewound.
pub async fn dismiss_rewound(pool: &Pool, thread_id: i64, now: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar(
        "UPDATE items SET state = 'dismissed', closed_by = 'nier', updated = ? WHERE thread_id = ? AND owner = 'agent' AND origin = 'task' AND state <> 'dismissed'
         AND event_id IN (SELECT id FROM events WHERE thread_id = ? AND rewound_at IS NOT NULL) RETURNING id",
    )
    .bind(now)
    .bind(thread_id)
    .bind(thread_id)
    .fetch_all(pool)
    .await
}

pub async fn last_event(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM events WHERE thread_id = ? AND transcript_id IS NULL AND rewound_at IS NULL ORDER BY seq DESC LIMIT 1").bind(thread_id).fetch_optional(pool).await
}

/// The number the engine's bookkeeping knows `item_id` by in this conversation, giving it the next one when it has none.
pub async fn number_of(pool: &Pool, thread_id: i64, item_id: i64) -> Result<i64, DbError> {
    let mut tx = begin_write(pool).await?;
    let found: Option<i64> = sqlx::query_scalar("SELECT num FROM thread_task_items WHERE thread_id = ? AND item_id = ?").bind(thread_id).bind(item_id).fetch_optional(&mut *tx).await?;
    let num = match found {
        Some(num) => num,
        None => {
            sqlx::query_scalar("INSERT INTO thread_task_items (thread_id, num, item_id) SELECT ?1, COALESCE(MAX(num), 0) + 1, ?2 FROM thread_task_items WHERE thread_id = ?1 RETURNING num")
                .bind(thread_id)
                .bind(item_id)
                .fetch_one(&mut *tx)
                .await?
        }
    };
    tx.commit().await?;
    Ok(num)
}

pub async fn item_of_number(pool: &Pool, thread_id: i64, num: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT item_id FROM thread_task_items WHERE thread_id = ? AND num = ?").bind(thread_id).bind(num).fetch_optional(pool).await
}

pub async fn link(pool: &Pool, thread_id: i64, session_id: &str, local_id: &str, num: i64) -> Result<(), DbError> {
    let mut c = pool.acquire().await?;
    link_in(&mut c, thread_id, session_id, local_id, num).await
}

async fn link_in(c: &mut SqliteConnection, thread_id: i64, session_id: &str, local_id: &str, num: i64) -> Result<(), DbError> {
    sqlx::query("INSERT OR REPLACE INTO thread_task_links (thread_id, session_id, local_id, num) VALUES (?, ?, ?, ?)").bind(thread_id).bind(session_id).bind(local_id).bind(num).execute(&mut *c).await?;
    Ok(())
}

pub async fn linked(pool: &Pool, thread_id: i64, session_id: &str, local_id: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT num FROM thread_task_links WHERE thread_id = ? AND session_id = ? AND local_id = ?").bind(thread_id).bind(session_id).bind(local_id).fetch_optional(pool).await
}

/// The items of the last `update_steps` of a session, by their place in that list.
pub async fn step_items(pool: &Pool, thread_id: i64, session_id: &str) -> Result<Vec<(i64, i64)>, DbError> {
    sqlx::query_as(
        "SELECT CAST(substr(l.local_id, 6) AS INTEGER), n.item_id FROM thread_task_links l JOIN thread_task_items n ON n.thread_id = l.thread_id AND n.num = l.num
         WHERE l.thread_id = ? AND l.session_id = ? AND l.local_id LIKE 'step:%' ORDER BY 1",
    )
    .bind(thread_id)
    .bind(session_id)
    .fetch_all(pool)
    .await
}

pub async fn set_step_links(pool: &Pool, thread_id: i64, session_id: &str, nums: &[i64]) -> Result<(), DbError> {
    let mut tx = begin_write(pool).await?;
    sqlx::query("DELETE FROM thread_task_links WHERE thread_id = ? AND session_id = ? AND local_id LIKE 'step:%'").bind(thread_id).bind(session_id).execute(&mut *tx).await?;
    for (i, num) in nums.iter().enumerate() {
        link_in(&mut tx, thread_id, session_id, &format!("step:{i}"), *num).await?;
    }
    tx.commit().await
}

pub async fn mark_step(pool: &Pool, tool_use_id: &str, thread_id: i64, now: i64) -> Result<bool, DbError> {
    let done = sqlx::query("INSERT OR IGNORE INTO thread_task_steps (tool_use_id, thread_id, applied) VALUES (?, ?, ?)").bind(tool_use_id).bind(thread_id).bind(now).execute(pool).await?;
    Ok(done.rows_affected() == 1)
}

pub async fn has_steps(pool: &Pool, thread_id: i64) -> Result<bool, DbError> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM thread_task_steps WHERE thread_id = ?").bind(thread_id).fetch_one(pool).await?;
    Ok(n > 0)
}

pub async fn threads_without_marker(pool: &Pool, marker_like: &str) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM threads WHERE 'backfill2:' || id NOT IN (SELECT tool_use_id FROM thread_task_steps WHERE tool_use_id LIKE ?) ORDER BY id").bind(marker_like).fetch_all(pool).await
}
