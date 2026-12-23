use super::{DbError, Pool};
use serde::Serialize;
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Clone, Debug, FromRow)]
pub struct EventRow {
    pub id: i64,
    pub thread_id: i64,
    pub seq: i64,
    pub ts: i64,
    pub kind: String,
    pub role: String,
    pub body_json: String,
    pub internal: bool,
    pub source_uuid: Option<String>,
}

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct SearchHit {
    pub event_id: i64,
    pub thread_id: i64,
    pub topic_id: i64,
    pub seq: i64,
    pub ts: i64,
    pub snippet: String,
}

pub struct NewEvent<'a> {
    pub thread_id: i64,
    pub topic_id: i64,
    pub ts: i64,
    pub kind: &'a str,
    pub role: &'a str,
    pub body_json: &'a str,
    pub internal: bool,
    pub source_uuid: Option<&'a str>,
    pub fts_text: Option<&'a str>,
}

macro_rules! event_select {
    ($tail:literal) => {
        concat!("SELECT id, thread_id, seq, ts, kind, role, body_json, internal, source_uuid FROM events ", $tail)
    };
}

pub async fn append(pool: &Pool, e: &NewEvent<'_>) -> Result<Option<EventRow>, DbError> {
    Ok(match append_ids(pool, e, &[]).await? {
        super::client_ids::Appended::Stored(row) => Some(row),
        _ => None,
    })
}

pub async fn append_ids(pool: &Pool, e: &NewEvent<'_>, client_ids: &[String]) -> Result<super::client_ids::Appended, DbError> {
    use super::client_ids::{Appended, claim};
    let mut tx = super::begin_write(pool).await?;
    let result = sqlx::query(
        "INSERT OR IGNORE INTO events (thread_id, seq, ts, kind, role, body_json, internal, source_uuid)
         SELECT ?1, COALESCE(MAX(seq), 0) + 1, ?2, ?3, ?4, ?5, ?6, ?7 FROM events WHERE thread_id = ?1",
    )
    .bind(e.thread_id).bind(e.ts).bind(e.kind).bind(e.role).bind(e.body_json).bind(e.internal).bind(e.source_uuid)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        tx.rollback().await?;
        return Ok(Appended::Ignored);
    }
    let id = result.last_insert_rowid();
    if let Some(existing) = claim(&mut tx, e.thread_id, client_ids, id).await? {
        tx.rollback().await?;
        return Ok(get(pool, existing).await?.map_or(Appended::Ignored, Appended::Duplicate));
    }
    if let Some(text) = e.fts_text {
        sqlx::query("INSERT INTO events_fts (rowid, text, thread_id, topic_id) VALUES (?, ?, ?, ?)").bind(id).bind(text).bind(e.thread_id).bind(e.topic_id).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE topics SET updated = ? WHERE id = ?").bind(e.ts).bind(e.topic_id).execute(&mut *tx).await?;
    let row = sqlx::query_as(event_select!("WHERE id = ?")).bind(id).fetch_optional(&mut *tx).await?;
    tx.commit().await?;
    Ok(row.map_or(Appended::Ignored, Appended::Stored))
}

pub struct NewImported<'a> {
    pub thread_id: i64,
    pub topic_id: i64,
    pub transcript_id: i64,
    pub ts: i64,
    pub kind: &'a str,
    pub role: &'a str,
    pub body_json: &'a str,
    pub source_uuid: &'a str,
    pub fts_text: Option<&'a str>,
}

pub async fn insert_imported(pool: &Pool, e: &NewImported<'_>) -> Result<Option<i64>, DbError> {
    let mut tx = super::begin_write(pool).await?;
    let result = sqlx::query(
        "INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal, source_uuid, transcript_id)
         SELECT ?1, COALESCE(MAX(seq), 0) + 1, ?2, ?3, ?4, ?5, 0, ?6, ?7 FROM events WHERE thread_id = ?1
         ON CONFLICT DO NOTHING",
    )
    .bind(e.thread_id)
    .bind(e.ts)
    .bind(e.kind)
    .bind(e.role)
    .bind(e.body_json)
    .bind(e.source_uuid)
    .bind(e.transcript_id)
    .execute(&mut *tx)
    .await?;
    if result.rows_affected() == 0 {
        tx.rollback().await?;
        return Ok(None);
    }
    let id = result.last_insert_rowid();
    if let Some(text) = e.fts_text {
        sqlx::query("INSERT INTO events_fts (rowid, text, thread_id, topic_id) VALUES (?, ?, ?, ?)").bind(id).bind(text).bind(e.thread_id).bind(e.topic_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(Some(id))
}

pub async fn delete_of_transcript(pool: &Pool, transcript_id: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    sqlx::query("DELETE FROM events_fts WHERE rowid IN (SELECT id FROM events WHERE transcript_id = ?)").bind(transcript_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM events WHERE transcript_id = ?").bind(transcript_id).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn events_of_transcript(pool: &Pool, transcript_id: i64, after: i64, limit: i64) -> Result<Vec<EventRow>, DbError> {
    sqlx::query_as(event_select!("WHERE transcript_id = ? AND id > ? ORDER BY ts, id LIMIT ?")).bind(transcript_id).bind(after).bind(limit).fetch_all(pool).await
}

pub async fn count_of_transcript(pool: &Pool, transcript_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM events WHERE transcript_id = ?").bind(transcript_id).fetch_one(pool).await
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<EventRow>, DbError> {
    sqlx::query_as(event_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn visible_page(pool: &Pool, thread_id: i64, before_seq: Option<i64>, limit: i64) -> Result<Vec<EventRow>, DbError> {
    let mut rows: Vec<EventRow> = sqlx::query_as(event_select!("WHERE thread_id = ? AND transcript_id IS NULL AND (internal = 0 OR (kind = 'marker' AND json_extract(body_json, '$.kind') = 'moved')) AND rewound_at IS NULL AND seq < ? ORDER BY seq DESC LIMIT ?"))
        .bind(thread_id)
        .bind(before_seq.unwrap_or(i64::MAX))
        .bind(limit)
        .fetch_all(pool)
        .await?;
    rows.reverse();
    Ok(rows)
}

pub async fn visible_after_seq(pool: &Pool, thread_id: i64, after_seq: i64, limit: i64) -> Result<Vec<EventRow>, DbError> {
    sqlx::query_as(event_select!("WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND seq > ? ORDER BY seq LIMIT ?")).bind(thread_id).bind(after_seq).bind(limit).fetch_all(pool).await
}

pub async fn seq_in_thread(pool: &Pool, thread_id: i64, event_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT seq FROM events WHERE id = ? AND thread_id = ?").bind(event_id).bind(thread_id).fetch_optional(pool).await
}

pub async fn live_user_text(pool: &Pool, thread_id: i64, event_id: i64) -> Result<Option<EventRow>, DbError> {
    sqlx::query_as(event_select!("WHERE id = ? AND thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND kind = 'user_text'")).bind(event_id).bind(thread_id).fetch_optional(pool).await
}

pub async fn count_messages_from(pool: &Pool, thread_id: i64, from_seq: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND kind IN ('user_text', 'assistant_text') AND seq >= ?").bind(thread_id).bind(from_seq).fetch_one(pool).await
}

pub async fn mark_rewound(pool: &Pool, thread_id: i64, from_seq: i64, now: i64) -> Result<u64, DbError> {
    let r = sqlx::query("UPDATE events SET rewound_at = ? WHERE thread_id = ? AND transcript_id IS NULL AND rewound_at IS NULL AND seq >= ?").bind(now).bind(thread_id).bind(from_seq).execute(pool).await?;
    Ok(r.rows_affected())
}

pub async fn tool_events_since(pool: &Pool, thread_id: i64, since_ts: i64) -> Result<Vec<EventRow>, DbError> {
    sqlx::query_as(event_select!("WHERE thread_id = ? AND transcript_id IS NULL AND rewound_at IS NULL AND kind IN ('tool_call', 'tool_result') AND ts >= ? ORDER BY seq")).bind(thread_id).bind(since_ts).fetch_all(pool).await
}

pub async fn max_id(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(id) FROM events WHERE thread_id = ?").bind(thread_id).fetch_one(pool).await
}

pub async fn last_sent_text(pool: &Pool, thread_id: i64) -> Result<Option<(i64, String)>, DbError> {
    sqlx::query_as(
        "SELECT id, COALESCE(json_extract(body_json, '$.sent_text'), json_extract(body_json, '$.text'), '') FROM events
         WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), 'delivered') = 'delivered' ORDER BY seq DESC LIMIT 1",
    )
    .bind(thread_id)
    .fetch_optional(pool)
    .await
}

pub async fn last_internal_text(pool: &Pool, thread_id: i64) -> Result<Option<String>, DbError> {
    sqlx::query_scalar(
        "SELECT COALESCE(json_extract(body_json, '$.text'), '') FROM events
         WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'user_text' AND internal = 1 AND rewound_at IS NULL ORDER BY seq DESC LIMIT 1",
    )
    .bind(thread_id)
    .fetch_optional(pool)
    .await
}

pub async fn open_ask_call(pool: &Pool, thread_id: i64) -> Result<Option<serde_json::Value>, DbError> {
    let sql = "SELECT body_json FROM events e WHERE e.thread_id = ? AND e.kind = 'tool_call' AND json_extract(e.body_json, '$.name') = 'AskUserQuestion' AND NOT EXISTS (SELECT 1 FROM events r WHERE r.thread_id = e.thread_id AND r.kind = 'tool_result' AND json_extract(r.body_json, '$.tool_use_id') = json_extract(e.body_json, '$.id')) ORDER BY e.id DESC LIMIT 1";
    let body: Option<String> = sqlx::query_scalar(sql).bind(thread_id).fetch_optional(pool).await?;
    body.map(|b| serde_json::from_str(&b).map_err(|e| sqlx::Error::Decode(Box::new(e)))).transpose()
}

pub async fn tool_pair(pool: &Pool, thread_id: i64, tool_use_id: &str) -> Result<(Option<EventRow>, Option<EventRow>), DbError> {
    let call = sqlx::query_as(event_select!("WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'tool_call' AND json_extract(body_json, '$.id') = ? ORDER BY seq LIMIT 1")).bind(thread_id).bind(tool_use_id).fetch_optional(pool).await?;
    let result = sqlx::query_as(event_select!("WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'tool_result' AND json_extract(body_json, '$.tool_use_id') = ? ORDER BY seq LIMIT 1")).bind(thread_id).bind(tool_use_id).fetch_optional(pool).await?;
    Ok((call, result))
}

pub async fn last_visible(pool: &Pool, thread_id: i64, limit: i64) -> Result<Vec<EventRow>, DbError> {
    last_visible_after(pool, thread_id, 0, limit).await
}

pub async fn last_visible_after(pool: &Pool, thread_id: i64, after_seq: i64, limit: i64) -> Result<Vec<EventRow>, DbError> {
    let mut rows: Vec<EventRow> = sqlx::query_as(event_select!("WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), '') NOT IN ('queued', 'failed') AND seq > ? ORDER BY seq DESC LIMIT ?"))
        .bind(thread_id)
        .bind(after_seq)
        .bind(limit)
        .fetch_all(pool)
        .await?;
    rows.reverse();
    Ok(rows)
}

pub async fn last_reset(pool: &Pool, thread_id: i64) -> Result<Option<(i64, i64, String)>, DbError> {
    sqlx::query_as(
        "SELECT seq, ts, json_extract(body_json, '$.kind') FROM events
         WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND kind = 'marker' AND json_extract(body_json, '$.kind') IN ('clear', 'rewind')
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(thread_id)
    .fetch_optional(pool)
    .await
}

pub async fn last_rewind_cut(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MIN(ts) FROM events WHERE thread_id = ?1 AND transcript_id IS NULL AND rewound_at = (SELECT MAX(rewound_at) FROM events WHERE thread_id = ?1 AND transcript_id IS NULL)").bind(thread_id).fetch_one(pool).await
}

pub async fn moves_since(pool: &Pool, thread_id: i64, since_ts: i64) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar("SELECT body_json FROM events WHERE thread_id = ? AND kind = 'marker' AND internal = 1 AND json_extract(body_json, '$.kind') = 'moved' AND ts >= ? ORDER BY seq").bind(thread_id).bind(since_ts).fetch_all(pool).await
}

pub async fn last_move_seq(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(seq) FROM events WHERE thread_id = ? AND kind = 'marker' AND internal = 1 AND json_extract(body_json, '$.kind') = 'moved'").bind(thread_id).fetch_one(pool).await
}

pub async fn last_move_ts(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(ts) FROM events WHERE thread_id = ? AND kind = 'marker' AND internal = 1 AND json_extract(body_json, '$.kind') = 'moved'").bind(thread_id).fetch_one(pool).await
}

pub async fn latest_swap(pool: &Pool, thread_id: i64) -> Result<Option<(i64, Option<String>)>, DbError> {
    sqlx::query_as(
        "SELECT seq, json_extract(body_json, '$.session_id') FROM events
         WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND kind = 'marker' AND json_extract(body_json, '$.kind') = 'swap'
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(thread_id)
    .fetch_optional(pool)
    .await
}

pub async fn latest_terminal_end(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(COALESCE(ended, started)) FROM transcripts WHERE thread_id = ? AND state = 'linked' AND origin = 'terminal' AND agent_id = ''").bind(thread_id).fetch_one(pool).await
}

pub async fn last_of_latest_terminal(pool: &Pool, thread_id: i64, limit: i64) -> Result<Vec<EventRow>, DbError> {
    let mut rows: Vec<EventRow> = sqlx::query_as(event_select!(
        "WHERE thread_id = ?1 AND internal = 0 AND kind IN ('user_text', 'assistant_text', 'tool_call') AND transcript_id = (SELECT id FROM transcripts WHERE thread_id = ?1 AND state = 'linked' AND origin = 'terminal' AND agent_id = '' ORDER BY COALESCE(ended, started) DESC LIMIT 1) ORDER BY ts DESC, id DESC LIMIT ?2"
    ))
    .bind(thread_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    rows.reverse();
    Ok(rows)
}

pub async fn count_visible_since(pool: &Pool, thread_id: i64, after_ts: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), '') NOT IN ('queued', 'failed') AND ts > ?").bind(thread_id).bind(after_ts).fetch_one(pool).await
}

pub async fn last_visible_ts(pool: &Pool, thread_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(ts) FROM events WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), '') NOT IN ('queued', 'failed') AND kind IN ('user_text', 'assistant_text')").bind(thread_id).fetch_one(pool).await
}

pub async fn has_notice(pool: &Pool, thread_id: i64, text: &str) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM events WHERE thread_id = ? AND kind = 'notice' AND json_extract(body_json, '$.text') = ?)").bind(thread_id).bind(text).fetch_one(pool).await
}

pub async fn with_source_uuid(pool: &Pool, uuid: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM events WHERE source_uuid = ?").bind(uuid).fetch_optional(pool).await
}

pub async fn claim_unconfirmed_user_text(pool: &Pool, thread_id: i64, text: &str, uuid: &str) -> Result<Option<i64>, DbError> {
    let id: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM events WHERE thread_id = ? AND transcript_id IS NULL AND rewound_at IS NULL AND kind IN ('user_text', 'results') AND (internal = 0 OR json_extract(body_json, '$.delivery') IS NOT NULL) AND source_uuid IS NULL
         AND replace(trim(COALESCE(json_extract(body_json, '$.sent_text'), json_extract(body_json, '$.text')), ' ' || char(9) || char(10) || char(13)), char(9), '    ') = ? ORDER BY seq LIMIT 1",
    )
    .bind(thread_id)
    .bind(text)
    .fetch_optional(pool)
    .await?;
    let Some(id) = id else { return Ok(None) };
    let done = sqlx::query("UPDATE events SET source_uuid = ? WHERE id = ? AND source_uuid IS NULL").bind(uuid).bind(id).execute(pool).await?;
    Ok((done.rows_affected() == 1).then_some(id))
}

pub async fn unclaimed_user_texts(pool: &Pool, thread_id: i64, limit: i64) -> Result<Vec<(i64, String)>, DbError> {
    sqlx::query_as(
        "SELECT id, replace(trim(COALESCE(json_extract(body_json, '$.sent_text'), json_extract(body_json, '$.text')), ' ' || char(9) || char(10) || char(13)), char(9), '    ') FROM events
         WHERE thread_id = ? AND transcript_id IS NULL AND rewound_at IS NULL AND kind IN ('user_text', 'results') AND (internal = 0 OR json_extract(body_json, '$.delivery') IS NOT NULL) AND source_uuid IS NULL ORDER BY seq DESC LIMIT ?",
    )
    .bind(thread_id)
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn claim_run(pool: &Pool, ids: &[i64], uuid: &str) -> Result<Option<i64>, DbError> {
    let mut tx = super::begin_write(pool).await?;
    for (n, id) in ids.iter().enumerate() {
        let value = if n == 0 { uuid.to_string() } else { format!("{uuid}#{}", n + 1) };
        let done = sqlx::query("UPDATE events SET source_uuid = ? WHERE id = ? AND source_uuid IS NULL").bind(value).bind(id).execute(&mut *tx).await?;
        if done.rows_affected() != 1 {
            tx.rollback().await?;
            return Ok(None);
        }
    }
    tx.commit().await?;
    Ok(ids.first().copied())
}

pub async fn count_undelivered(pool: &Pool, thread_id: i64, older_than_ts: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND source_uuid IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), '') <> 'failed' AND ts < ?")
        .bind(thread_id)
        .bind(older_than_ts)
        .fetch_one(pool)
        .await
}

pub async fn count_user_texts_with_prefix_since(pool: &Pool, thread_id: i64, prefix: &str, since_ts: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND kind = 'user_text' AND ts >= ? AND substr(json_extract(body_json, '$.text'), 1, ?) = ?")
        .bind(thread_id)
        .bind(since_ts)
        .bind(prefix.chars().count() as i64)
        .bind(prefix)
        .fetch_one(pool)
        .await
}

#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct MissingEcho {
    pub id: i64,
    pub text: String,
    pub repair: Option<String>,
    pub repair_at: Option<i64>,
}

pub async fn missing_echo(pool: &Pool, thread_id: i64, older_than_ts: i64) -> Result<Vec<MissingEcho>, DbError> {
    sqlx::query_as(
        "SELECT id, COALESCE(json_extract(body_json, '$.sent_text'), json_extract(body_json, '$.text'), '') AS text, json_extract(body_json, '$.repair') AS repair, json_extract(body_json, '$.repair_at') AS repair_at
         FROM events WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND source_uuid IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), 'delivered') = 'delivered'
         AND json_extract(body_json, '$.echo_lost') IS NULL AND ts < ? ORDER BY seq",
    )
    .bind(thread_id)
    .bind(older_than_ts)
    .fetch_all(pool)
    .await
}

pub async fn set_repair(pool: &Pool, id: i64, repair: &str, at: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.repair', ?, '$.repair_at', ?) WHERE id = ?").bind(repair).bind(at).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn clear_repair(pool: &Pool, id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE events SET body_json = json_remove(body_json, '$.repair', '$.repair_at') WHERE id = ?").bind(id).execute(pool).await?;
    Ok(())
}

pub async fn mark_echo_lost(pool: &Pool, from_ts: i64, to_ts: i64) -> Result<u64, DbError> {
    let done = sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.echo_lost', 'disk full') WHERE transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND source_uuid IS NULL AND COALESCE(json_extract(body_json, '$.delivery'), 'delivered') = 'delivered' AND ts >= ? AND ts <= ?")
        .bind(from_ts)
        .bind(to_ts)
        .execute(pool)
        .await?;
    Ok(done.rows_affected())
}

pub async fn delivered_unechoed(pool: &Pool, thread_id: i64, before_ts: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM events WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND source_uuid IS NULL AND json_extract(body_json, '$.delivery') = 'delivered' AND ts < ? ORDER BY seq")
        .bind(thread_id)
        .bind(before_ts)
        .fetch_all(pool)
        .await
}

pub async fn set_read(pool: &Pool, ids: &[i64], at: i64, by: &str) -> Result<Vec<i64>, DbError> {
    let mut changed = Vec::new();
    for id in ids {
        let done = sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.read_at', ?, '$.read_by', ?) WHERE id = ? AND kind = 'user_text' AND json_extract(body_json, '$.read_at') IS NULL")
            .bind(at)
            .bind(by)
            .bind(id)
            .execute(pool)
            .await?;
        if done.rows_affected() == 1 {
            changed.push(*id);
        }
    }
    Ok(changed)
}

pub async fn set_during_form(pool: &Pool, id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.during_form', json('true')) WHERE id = ?").bind(id).execute(pool).await?;
    Ok(())
}

pub async fn unread_by_reaction(pool: &Pool, thread_id: i64, until_ts: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar(
        "SELECT id FROM events WHERE thread_id = ? AND transcript_id IS NULL AND kind = 'user_text' AND internal = 0 AND rewound_at IS NULL AND json_extract(body_json, '$.delivery') = 'delivered'
         AND json_extract(body_json, '$.read_at') IS NULL AND ts <= ? AND (json_extract(body_json, '$.during_form') = 1 OR substr(json_extract(body_json, '$.text'), 1, 1) = '/') ORDER BY seq",
    )
    .bind(thread_id)
    .bind(until_ts)
    .fetch_all(pool)
    .await
}

pub async fn set_delivery(pool: &Pool, id: i64, delivery: &str, error: Option<&str>) -> Result<(), DbError> {
    match error {
        Some(e) => sqlx::query("UPDATE events SET body_json = json_set(body_json, '$.delivery', ?, '$.error', ?) WHERE id = ?").bind(delivery).bind(e).bind(id).execute(pool).await?,
        None => sqlx::query("UPDATE events SET body_json = json_remove(json_set(body_json, '$.delivery', ?), '$.error') WHERE id = ?").bind(delivery).bind(id).execute(pool).await?,
    };
    Ok(())
}

pub async fn withdraw(pool: &Pool, thread_id: i64, id: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    sqlx::query("UPDATE events SET internal = 1 WHERE id = ? AND thread_id = ?").bind(id).bind(thread_id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM events_fts WHERE rowid = ?").bind(id).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn fail_stale_queued(pool: &Pool, error: &str, held_error: &str) -> Result<Vec<(i64, i64)>, DbError> {
    let mut tx = super::begin_write(pool).await?;
    let superseded: Vec<i64> = sqlx::query_scalar("UPDATE events SET internal = 1, body_json = json_set(body_json, '$.delivery', 'failed', '$.error', ?) WHERE kind = 'user_text' AND rewound_at IS NULL AND json_extract(body_json, '$.delivery') = 'queued' AND json_extract(body_json, '$.from_held') = 1 RETURNING id")
        .bind(held_error)
        .fetch_all(&mut *tx)
        .await?;
    for id in superseded {
        sqlx::query("DELETE FROM events_fts WHERE rowid = ?").bind(id).execute(&mut *tx).await?;
    }
    let rows = sqlx::query_as("UPDATE events SET body_json = json_set(body_json, '$.delivery', 'failed', '$.error', ?) WHERE kind = 'user_text' AND rewound_at IS NULL AND json_extract(body_json, '$.delivery') = 'queued' RETURNING thread_id, id")
        .bind(error)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(rows)
}

pub async fn failed_with(pool: &Pool, ids: &[i64], errors: Option<[&str; 2]>) -> Result<Vec<i64>, DbError> {
    let mut tx = super::begin_write(pool).await?;
    let mut found = Vec::new();
    for id in ids {
        let done: Option<i64> = sqlx::query_scalar("UPDATE events SET body_json = json_remove(json_set(body_json, '$.delivery', 'delivered'), '$.error') WHERE id = ? AND json_extract(body_json, '$.delivery') = 'failed' AND (? OR json_extract(body_json, '$.error') IN (?, ?)) RETURNING id")
            .bind(id)
            .bind(errors.is_none())
            .bind(errors.map_or("", |e| e[0])).bind(errors.map_or("", |e| e[1]))
            .fetch_optional(&mut *tx)
            .await?;
        found.extend(done);
    }
    tx.commit().await?;
    Ok(found)
}

pub async fn unread_reply(pool: &Pool, thread_id: i64) -> Result<bool, DbError> {
    let last: Option<(String, i64)> = sqlx::query_as("SELECT kind, seq FROM events WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND kind IN ('user_text', 'assistant_text') ORDER BY seq DESC LIMIT 1")
        .bind(thread_id)
        .fetch_optional(pool)
        .await?;
    let Some((kind, seq)) = last else { return Ok(false) };
    if kind != "assistant_text" {
        return Ok(false);
    }
    let read: i64 = sqlx::query_scalar("SELECT read_seq FROM threads WHERE id = ?").bind(thread_id).fetch_optional(pool).await?.unwrap_or(0);
    Ok(seq > read)
}

pub async fn mark_read(pool: &Pool, thread_id: i64, seq: Option<i64>) -> Result<i64, DbError> {
    sqlx::query_scalar("UPDATE threads SET read_seq = MAX(read_seq, COALESCE(?2, (SELECT COALESCE(MAX(seq), 0) FROM events WHERE thread_id = ?1))) WHERE id = ?1 RETURNING read_seq")
        .bind(thread_id)
        .bind(seq)
        .fetch_optional(pool)
        .await
        .map(|v| v.unwrap_or(0))
}

pub async fn last_text_kind(pool: &Pool, thread_id: i64) -> Result<Option<String>, DbError> {
    sqlx::query_scalar("SELECT kind FROM events WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND kind IN ('user_text', 'assistant_text') ORDER BY seq DESC LIMIT 1").bind(thread_id).fetch_optional(pool).await
}

pub async fn last_event_kind(pool: &Pool, thread_id: i64) -> Result<Option<String>, DbError> {
    sqlx::query_scalar("SELECT kind FROM events WHERE thread_id = ? AND transcript_id IS NULL AND rewound_at IS NULL AND kind IN ('user_text', 'assistant_text', 'tool_call', 'tool_result') ORDER BY seq DESC LIMIT 1")
        .bind(thread_id)
        .fetch_optional(pool)
        .await
}

pub async fn search(pool: &Pool, match_expr: &str, topic_id: Option<i64>, limit: i64, live_only: bool) -> Result<Vec<SearchHit>, DbError> {
    sqlx::query_as(
        "SELECT e.id AS event_id, e.thread_id AS thread_id, f.topic_id AS topic_id, e.seq AS seq, e.ts AS ts,
                snippet(events_fts, 0, '[', ']', '...', 12) AS snippet
         FROM events_fts f JOIN events e ON e.id = f.rowid
         WHERE events_fts MATCH ?1 AND (?2 IS NULL OR f.topic_id = ?2) AND (?4 = 0 OR e.rewound_at IS NULL)
         ORDER BY rank LIMIT ?3",
    )
    .bind(match_expr)
    .bind(topic_id)
    .bind(limit)
    .bind(live_only)
    .fetch_all(pool)
    .await
}

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct AllHit {
    pub kind: String,
    pub topic_id: i64,
    pub topic_name: String,
    pub thread_id: Option<i64>,
    pub thread_title: Option<String>,
    pub event_id: Option<i64>,
    pub seq: Option<i64>,
    pub transcript_id: Option<i64>,
    pub ts: i64,
    pub snippet: String,
    pub archived: bool,
}

pub async fn search_all_messages(pool: &Pool, match_expr: &str, limit: i64) -> Result<Vec<AllHit>, DbError> {
    sqlx::query_as(
        "SELECT 'message' AS kind, th.topic_id AS topic_id, t.name AS topic_name, e.thread_id AS thread_id, th.title AS thread_title,
                e.id AS event_id, e.seq AS seq, e.transcript_id AS transcript_id, e.ts AS ts,
                snippet(events_fts, 0, '[', ']', '...', 12) AS snippet, (th.archived = 1 OR t.state = 'archived') AS archived
         FROM events_fts f JOIN events e ON e.id = f.rowid JOIN threads th ON th.id = e.thread_id JOIN topics t ON t.id = th.topic_id
         LEFT JOIN transcripts tr ON tr.id = e.transcript_id
         WHERE events_fts MATCH ?1 AND t.private = 0 AND e.internal = 0 AND e.rewound_at IS NULL AND (tr.id IS NULL OR tr.state NOT IN ('private', 'culled'))
         ORDER BY rank, e.ts DESC LIMIT ?2",
    )
    .bind(match_expr)
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn search_all_topics(pool: &Pool, like_terms: &str, limit: i64) -> Result<Vec<AllHit>, DbError> {
    sqlx::query_as(
        "SELECT 'topic' AS kind, t.id AS topic_id, t.name AS topic_name, NULL AS thread_id, NULL AS thread_title, NULL AS event_id, NULL AS seq, NULL AS transcript_id,
                t.updated AS ts, COALESCE(NULLIF(t.goal, ''), t.name) AS snippet, t.state = 'archived' AS archived
         FROM topics t
         WHERE t.private = 0 AND NOT EXISTS (SELECT 1 FROM json_each(?1) j WHERE (t.name || ' ' || COALESCE(t.goal, '')) NOT LIKE '%' || j.value || '%' ESCAPE '\\')
         ORDER BY t.updated DESC LIMIT ?2",
    )
    .bind(like_terms)
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn search_all_sessions(pool: &Pool, like_terms: &str, limit: i64) -> Result<Vec<AllHit>, DbError> {
    sqlx::query_as(
        "WITH s AS (
           SELECT tr.id, tr.thread_id, tr.started,
                  NULLIF(CASE WHEN tr.title LIKE '<%' THEN '' ELSE COALESCE(tr.title, '') END, '') AS title,
                  (SELECT group_concat(u.value, ' ') FROM json_each(tr.first_user) u WHERE u.value NOT LIKE '<%' AND instr(u.value, '[nier-internal]') = 0) AS said
           FROM transcripts tr
           WHERE tr.agent_id = '' AND tr.thread_id IS NOT NULL AND tr.state NOT IN ('private', 'culled')
         )
         SELECT 'session' AS kind, th.topic_id AS topic_id, t.name AS topic_name, s.thread_id AS thread_id, th.title AS thread_title, NULL AS event_id, NULL AS seq,
                s.id AS transcript_id, s.started AS ts, substr(COALESCE(s.title, s.said, ''), 1, 200) AS snippet, (th.archived = 1 OR t.state = 'archived') AS archived
         FROM s JOIN threads th ON th.id = s.thread_id JOIN topics t ON t.id = th.topic_id
         WHERE t.private = 0 AND NOT EXISTS (SELECT 1 FROM json_each(?1) j WHERE (COALESCE(s.title, '') || ' ' || COALESCE(s.said, '')) NOT LIKE '%' || j.value || '%' ESCAPE '\\')
         ORDER BY s.started DESC LIMIT ?2",
    )
    .bind(like_terms)
    .bind(limit)
    .fetch_all(pool)
    .await
}

pub async fn is_rewound(pool: &Pool, id: i64) -> Result<bool, DbError> {
    let at: Option<Option<i64>> = sqlx::query_scalar("SELECT rewound_at FROM events WHERE id = ?").bind(id).fetch_optional(pool).await?;
    Ok(at.flatten().is_some())
}
