use super::{DbError, Pool, begin_write};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Clone, Debug, Default, FromRow)]
pub struct ItemRow {
    pub id: i64,
    pub kind: String,
    pub text: String,
    pub short: String,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub blocking: bool,
    pub state: String,
    pub choice: Option<String>,
    pub note: Option<String>,
    pub choices_json: Option<String>,
    pub allow_other: bool,
    pub pending_id: Option<i64>,
    pub cmd: Option<String>,
    pub name: Option<String>,
    pub what: Option<String>,
    pub sudo: bool,
    pub body: Option<String>,
    pub source_file: Option<String>,
    pub source_line: Option<i64>,
    pub source_text: Option<String>,
    pub run_state: Option<String>,
    pub exit_code: Option<i64>,
    pub log_path: Option<String>,
    pub closed_line: Option<String>,
    pub closed_fail: bool,
    pub result_json: Option<String>,
    pub target_topic_id: Option<i64>,
    pub lane: Option<String>,
    pub laposte_mid: Option<String>,
    pub owner: String,
    pub closed_by: Option<String>,
    pub origin: Option<String>,
    pub event_id: Option<i64>,
    pub not_before: Option<i64>,
    pub woken_at: Option<i64>,
    pub after_ids: Option<String>,
    pub task_state: Option<String>,
    pub progress: Option<i64>,
    pub task_note: Option<String>,
    pub during_item: Option<i64>,
    pub created: i64,
    pub updated: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemSnap {
    pub id: i64,
    pub state: String,
    pub choice: Option<String>,
    pub note: Option<String>,
    pub closed_line: Option<String>,
    pub closed_fail: bool,
    pub closed_by: Option<String>,
    pub text: String,
    pub short: String,
    pub topic_id: Option<i64>,
    pub owner: String,
    #[serde(default)]
    pub not_before: Option<i64>,
    #[serde(default)]
    pub after: Vec<i64>,
    /// The single link of a change recorded before there could be several.
    #[serde(default, skip_serializing)]
    pub after_item: Option<i64>,
}

impl ItemRow {
    pub fn ran(&self) -> bool {
        self.run_state.as_deref().is_some_and(|s| s != "cancelled")
    }

    /// The ids this item comes after, lowest first.
    pub fn after(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.after_ids.as_deref().unwrap_or_default().split(',').filter_map(|s| s.parse().ok()).collect();
        ids.sort_unstable();
        ids
    }

    /// An agent's own to-do: a task of the road map.
    pub fn is_task(&self) -> bool {
        self.owner == "agent" && matches!(self.kind.as_str(), "later" | "check")
    }

    pub fn failed_script(&self) -> bool {
        self.kind == "script" && self.run_state.as_deref() == Some("failed")
    }
}

impl ItemSnap {
    pub fn of(r: &ItemRow) -> Self {
        ItemSnap {
            id: r.id,
            state: r.state.clone(),
            choice: r.choice.clone(),
            note: r.note.clone(),
            closed_line: r.closed_line.clone(),
            closed_fail: r.closed_fail,
            closed_by: r.closed_by.clone(),
            text: r.text.clone(),
            short: r.short.clone(),
            topic_id: r.topic_id,
            owner: r.owner.clone(),
            not_before: r.not_before,
            after: r.after(),
            after_item: None,
        }
    }

    pub fn upgraded(mut self) -> Self {
        if let Some(id) = self.after_item.take()
            && self.after.is_empty()
        {
            self.after = vec![id];
        }
        self
    }
}

/// Who an item is for: the person (Later, needs you) or the agent sessions of its topic (their own to-do).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Owner {
    #[default]
    Person,
    Agent,
}

impl Owner {
    pub fn as_str(self) -> &'static str {
        match self {
            Owner::Person => "person",
            Owner::Agent => "agent",
        }
    }
}

/// Who closed or dismissed an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Person,
    Agent,
    Nier,
}

impl By {
    pub fn as_str(self) -> &'static str {
        match self {
            By::Person => "person",
            By::Agent => "agent",
            By::Nier => "nier",
        }
    }
}

macro_rules! item_select {
    ($tail:literal) => {
        concat!(
            "SELECT id, kind, text, short, topic_id, thread_id, blocking, state, choice, note, choices_json, allow_other, pending_id, cmd, name, what, sudo, body, \
             source_file, source_line, source_text, run_state, exit_code, log_path, closed_line, closed_fail, result_json, target_topic_id, lane, laposte_mid, owner, closed_by, origin, event_id, not_before, woken_at, (SELECT group_concat(after_id) FROM item_links WHERE item_links.item_id = items.id) AS after_ids, task_state, progress, task_note, during_item, created, updated FROM items ",
            $tail
        )
    };
}

pub(crate) use item_select;

#[derive(Default, Clone)]
pub struct NewItem {
    pub kind: String,
    pub text: String,
    pub short: String,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub blocking: bool,
    pub choices_json: Option<String>,
    pub allow_other: bool,
    pub pending_id: Option<i64>,
    pub cmd: Option<String>,
    pub name: Option<String>,
    pub what: Option<String>,
    pub sudo: bool,
    pub body: Option<String>,
    pub source_file: Option<String>,
    pub source_line: Option<i64>,
    pub source_text: Option<String>,
    pub target_topic_id: Option<i64>,
    pub lane: Option<String>,
    pub laposte_mid: Option<String>,
    pub owner: Owner,
    pub origin: Option<String>,
    pub event_id: Option<i64>,
}

pub async fn insert(pool: &Pool, n: &NewItem, now: i64) -> Result<ItemRow, DbError> {
    let id = sqlx::query(
        "INSERT INTO items (kind, text, short, topic_id, thread_id, blocking, choices_json, allow_other, pending_id, cmd, name, what, sudo, body, source_file, source_line, source_text, target_topic_id, lane, laposte_mid, owner, origin, event_id, created, updated)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&n.kind)
    .bind(&n.text)
    .bind(&n.short)
    .bind(n.topic_id)
    .bind(n.thread_id)
    .bind(n.blocking)
    .bind(&n.choices_json)
    .bind(n.allow_other)
    .bind(n.pending_id)
    .bind(&n.cmd)
    .bind(&n.name)
    .bind(&n.what)
    .bind(n.sudo)
    .bind(&n.body)
    .bind(&n.source_file)
    .bind(n.source_line)
    .bind(&n.source_text)
    .bind(n.target_topic_id)
    .bind(&n.lane)
    .bind(&n.laposte_mid)
    .bind(n.owner.as_str())
    .bind(&n.origin)
    .bind(n.event_id)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?
    .last_insert_rowid();
    get(pool, id).await?.ok_or(DbError::RowNotFound)
}

pub async fn set_body(pool: &Pool, id: i64, body: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET body = ?, updated = ? WHERE id = ?").bind(body).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn by_pending(pool: &Pool, pending_id: i64) -> Result<Option<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE pending_id = ?")).bind(pending_id).fetch_optional(pool).await
}

pub async fn list(pool: &Pool, topic_id: Option<i64>, blocking: Option<bool>, include_closed: bool) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!(
        "WHERE (?1 IS NULL OR topic_id = ?1) AND (?2 IS NULL OR blocking = ?2) AND (?3 = 1 OR state IN ('open', 'selected')) ORDER BY id"
    ))
    .bind(topic_id)
    .bind(blocking)
    .bind(include_closed)
    .fetch_all(pool)
    .await
}

pub async fn outbox(pool: &Pool, topic_id: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE topic_id = ? AND state = 'selected' ORDER BY id")).bind(topic_id).fetch_all(pool).await
}

pub async fn blocking_open_count(pool: &Pool, thread_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM items WHERE thread_id = ? AND blocking = 1 AND state IN ('open', 'selected')").bind(thread_id).fetch_one(pool).await
}

pub async fn select(pool: &Pool, id: i64, choice: Option<&str>, note: Option<&str>, now: i64) -> Result<bool, DbError> {
    Ok(sqlx::query("UPDATE items SET state = 'selected', choice = ?, note = ?, updated = ? WHERE id = ? AND state = 'open'").bind(choice).bind(note).bind(now).bind(id).execute(pool).await?.rows_affected() == 1)
}

pub async fn undo(pool: &Pool, id: i64, now: i64) -> Result<bool, DbError> {
    Ok(sqlx::query("UPDATE items SET state = 'open', choice = NULL, note = NULL, updated = ? WHERE id = ? AND state = 'selected'").bind(now).bind(id).execute(pool).await?.rows_affected() == 1)
}

pub async fn close(pool: &Pool, id: i64, line: &str, fail: bool, by: By, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET state = 'closed', closed_line = ?, closed_fail = ?, closed_by = ?, updated = ? WHERE id = ? AND state IN ('open', 'selected')").bind(line).bind(fail).bind(by.as_str()).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn close_from(pool: &Pool, id: i64, from_state: &str, line: &str, by: By, now: i64) -> Result<bool, DbError> {
    let r = sqlx::query("UPDATE items SET state = 'closed', closed_line = ?, closed_fail = 0, closed_by = ?, updated = ? WHERE id = ? AND state = ?")
        .bind(line)
        .bind(by.as_str())
        .bind(now)
        .bind(id)
        .bind(from_state)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn close_with_result(pool: &Pool, id: i64, line: &str, result_json: &str, by: By, now: i64) -> Result<bool, DbError> {
    let r = sqlx::query("UPDATE items SET state = 'closed', closed_line = ?, closed_fail = 0, result_json = ?, closed_by = ?, updated = ? WHERE id = ? AND state = 'open'").bind(line).bind(result_json).bind(by.as_str()).bind(now).bind(id).execute(pool).await?;
    Ok(r.rows_affected() == 1)
}

pub async fn close_answered(pool: &Pool, id: i64, choice: &str, line: &str, result_json: &str, now: i64) -> Result<bool, DbError> {
    let r = sqlx::query("UPDATE items SET state = 'closed', choice = ?, closed_line = ?, closed_fail = 0, result_json = ?, closed_by = ?, updated = ? WHERE id = ? AND state = 'open'")
        .bind(choice)
        .bind(line)
        .bind(result_json)
        .bind(By::Person.as_str())
        .bind(now)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn dismiss(pool: &Pool, id: i64, by: By, now: i64) -> Result<bool, DbError> {
    Ok(sqlx::query("UPDATE items SET state = 'dismissed', closed_by = ?, updated = ? WHERE id = ? AND state IN ('open', 'selected')").bind(by.as_str()).bind(now).bind(id).execute(pool).await?.rows_affected() == 1)
}

pub async fn ended_since(pool: &Pool, topic_id: Option<i64>, since: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE state IN ('closed', 'dismissed') AND updated >= ?1 AND (?2 IS NULL OR topic_id = ?2) ORDER BY updated DESC, id DESC")).bind(since).bind(topic_id).fetch_all(pool).await
}

pub async fn by_source(pool: &Pool, file: &str, text: &str) -> Result<Option<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE source_file = ? AND source_text = ? ORDER BY id DESC LIMIT 1")).bind(file).bind(text).fetch_optional(pool).await
}

pub async fn set_topic(pool: &Pool, id: i64, topic_id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET topic_id = ? WHERE id = ?").bind(topic_id).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn set_text_topic(pool: &Pool, id: i64, from_state: &str, text: &str, short: &str, topic_id: i64, now: i64) -> Result<bool, DbError> {
    let r = sqlx::query("UPDATE items SET text = ?, short = ?, topic_id = ?, updated = ? WHERE id = ? AND state = ?")
        .bind(text)
        .bind(short)
        .bind(topic_id)
        .bind(now)
        .bind(id)
        .bind(from_state)
        .execute(pool)
        .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn set_owner(pool: &Pool, id: i64, from_state: &str, owner: &str, now: i64) -> Result<bool, DbError> {
    let r =
        sqlx::query("UPDATE items SET owner = ?, updated = ? WHERE id = ? AND state = ?").bind(owner).bind(now).bind(id).bind(from_state).execute(pool).await?;
    Ok(r.rows_affected() == 1)
}

pub async fn running_scripts(pool: &Pool) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE kind = 'script' AND run_state = 'running' ORDER BY id")).fetch_all(pool).await
}

pub async fn start_run(pool: &Pool, id: i64, log_path: &str, now: i64) -> Result<bool, DbError> {
    let r = sqlx::query("UPDATE items SET run_state = 'running', exit_code = NULL, log_path = ?, updated = ? WHERE id = ? AND kind = 'script' AND state = 'open' AND run_state IS NOT 'running'").bind(log_path).bind(now).bind(id).execute(pool).await?;
    Ok(r.rows_affected() == 1)
}

pub async fn restart_run(pool: &Pool, id: i64, log_path: &str, now: i64) -> Result<bool, DbError> {
    let r = sqlx::query(
        "UPDATE items SET state = 'open', run_state = 'running', choice = NULL, note = NULL, exit_code = NULL, closed_line = NULL, closed_by = NULL, closed_fail = 0, log_path = ?, updated = ? \
         WHERE id = ? AND kind = 'script' AND state = 'closed' AND run_state = 'failed'",
    )
    .bind(log_path)
    .bind(now)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() == 1)
}

pub async fn cancel_run(pool: &Pool, id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET run_state = 'cancelled', exit_code = NULL, updated = ? WHERE id = ? AND run_state = 'running'").bind(now).bind(id).execute(pool).await?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FailedRun {
    pub choice: Option<String>,
    pub note: Option<String>,
    pub exit_code: Option<i64>,
    pub closed_line: Option<String>,
    pub closed_by: Option<String>,
}

pub async fn restore_failed_run(pool: &Pool, id: i64, was: &FailedRun, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET state = 'closed', run_state = 'failed', choice = ?, note = ?, exit_code = ?, closed_line = ?, closed_fail = 1, closed_by = ?, updated = ? WHERE id = ? AND run_state = 'running'")
        .bind(&was.choice)
        .bind(&was.note)
        .bind(was.exit_code)
        .bind(&was.closed_line)
        .bind(&was.closed_by)
        .bind(now)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_run(pool: &Pool, id: i64, state: &str, exit_code: Option<i64>, log_path: Option<&str>, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET run_state = ?, exit_code = COALESCE(?, exit_code), log_path = COALESCE(?, log_path), updated = ? WHERE id = ?").bind(state).bind(exit_code).bind(log_path).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn find_open_text(pool: &Pool, topic_id: i64, kind: &str, text: &str) -> Result<Option<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE topic_id = ? AND kind = ? AND text = ? AND laposte_mid IS NULL AND state IN ('open', 'selected') ORDER BY id LIMIT 1")).bind(topic_id).bind(kind).bind(text).fetch_optional(pool).await
}

pub async fn latest_named(pool: &Pool, topic_id: i64, kind: &str, name: &str) -> Result<Option<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE topic_id = ? AND kind = ? AND name = ? ORDER BY id DESC LIMIT 1")).bind(topic_id).bind(kind).bind(name).fetch_optional(pool).await
}

pub async fn open_named_prefix(pool: &Pool, prefix: &str) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE substr(name, 1, length(?1)) = ?1 AND state IN ('open', 'selected') ORDER BY id")).bind(prefix).fetch_all(pool).await
}

pub async fn open_of_kind(pool: &Pool, topic_id: i64, kind: &str) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE topic_id = ? AND kind = ? AND pending_id IS NULL AND laposte_mid IS NULL AND state IN ('open', 'selected') ORDER BY id")).bind(topic_id).bind(kind).fetch_all(pool).await
}

pub async fn open_of_thread(pool: &Pool, thread_id: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE thread_id = ? AND state IN ('open', 'selected') ORDER BY id")).bind(thread_id).fetch_all(pool).await
}

pub async fn open_of_topic_for_person(pool: &Pool, topic_id: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE topic_id = ? AND owner = 'person' AND state IN ('open', 'selected') ORDER BY id")).bind(topic_id).fetch_all(pool).await
}

pub async fn made_for_person_since(pool: &Pool, topic_id: i64, thread_id: i64, since: i64) -> Result<Vec<ItemRow>, DbError> {
    sqlx::query_as(item_select!("WHERE topic_id = ? AND thread_id = ? AND owner = 'person' AND COALESCE(origin, '') != 'auto' AND state IN ('open', 'selected') AND created >= ? ORDER BY id"))
        .bind(topic_id)
        .bind(thread_id)
        .bind(since)
        .fetch_all(pool)
        .await
}

pub async fn auto_items_on(pool: &Pool, topic_id: i64) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM topic_auto_items_off WHERE topic_id = ?").bind(topic_id).fetch_one(pool).await? == 0)
}

pub async fn set_auto_items(pool: &Pool, topic_id: i64, on: bool) -> Result<(), DbError> {
    let sql = if on { "DELETE FROM topic_auto_items_off WHERE topic_id = ?" } else { "INSERT OR IGNORE INTO topic_auto_items_off (topic_id) VALUES (?)" };
    sqlx::query(sql).bind(topic_id).execute(pool).await?;
    Ok(())
}

pub async fn reopen(pool: &Pool, id: i64, now: i64) -> Result<bool, DbError> {
    let res = sqlx::query("UPDATE items SET state = 'open', choice = NULL, note = NULL, closed_line = NULL, closed_fail = 0, closed_by = NULL, updated = ? WHERE id = ? AND state IN ('closed', 'dismissed')").bind(now).bind(id).execute(pool).await;
    match res {
        Ok(r) => Ok(r.rows_affected() == 1),
        Err(e) if e.as_database_error().is_some_and(|d| d.is_unique_violation()) => Ok(false),
        Err(e) => Err(e),
    }
}

pub async fn restore_snap(pool: &Pool, expected: &ItemSnap, snap: &ItemSnap, now: i64) -> Result<bool, DbError> {
    let mut tx = begin_write(pool).await?;
    let current: Option<ItemRow> = sqlx::query_as(item_select!("WHERE id = ?")).bind(snap.id).fetch_optional(&mut *tx).await?;
    if current.map(|r| ItemSnap::of(&r)).as_ref() != Some(expected) {
        return Ok(false);
    }
    let res = sqlx::query(
        "UPDATE items SET state = ?1, choice = ?2, note = ?3, closed_line = ?4, closed_fail = ?5, closed_by = ?6, text = ?7, short = ?8, topic_id = ?9, owner = ?10, not_before = ?11, \
         woken_at = CASE WHEN not_before IS ?11 AND ?12 = 0 THEN woken_at ELSE NULL END, updated = ?13 WHERE id = ?14",
    )
    .bind(&snap.state)
    .bind(&snap.choice)
    .bind(&snap.note)
    .bind(&snap.closed_line)
    .bind(snap.closed_fail)
    .bind(&snap.closed_by)
    .bind(&snap.text)
    .bind(&snap.short)
    .bind(snap.topic_id)
    .bind(&snap.owner)
    .bind(snap.not_before)
    .bind(snap.after != expected.after)
    .bind(now)
    .bind(snap.id)
    .execute(&mut *tx)
    .await;
    match res {
        Ok(_) => {}
        Err(e) if e.as_database_error().is_some_and(|d| d.is_unique_violation()) => return Ok(false),
        Err(e) => return Err(e),
    }
    super::item_links::replace(&mut tx, snap.id, &snap.after).await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn assistant_text_after(pool: &Pool, thread_id: i64, event_id: i64) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM events WHERE thread_id = ? AND id > ? AND kind = 'assistant_text' AND internal = 0 AND rewound_at IS NULL)").bind(thread_id).bind(event_id).fetch_one(pool).await
}
