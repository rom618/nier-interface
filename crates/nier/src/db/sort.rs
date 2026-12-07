use super::{DbError, Pool};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct ProposalRow {
    pub id: i64,
    pub run_id: i64,
    pub topic_id: Option<i64>,
    pub subject: String,
    pub group_key: Option<String>,
    pub transcript_ids: Option<String>,
    pub topic_state: Option<String>,
    pub action: String,
    pub target: Option<String>,
    pub reason: String,
    pub state: String,
    pub applied_note: Option<String>,
    pub created: i64,
    pub decided: Option<i64>,
}

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct RunRow {
    pub id: i64,
    pub topic_id: Option<i64>,
    pub state: String,
    pub folders: i64,
    pub created: i64,
    pub finished: Option<i64>,
    pub kind: String,
}

pub async fn insert_run(pool: &Pool, topic_id: Option<i64>, folders: i64, kind: &str, now: i64) -> Result<i64, DbError> {
    Ok(sqlx::query("INSERT INTO sort_runs (topic_id, folders, kind, created) VALUES (?, ?, ?, ?)").bind(topic_id).bind(folders).bind(kind).bind(now).execute(pool).await?.last_insert_rowid())
}

pub async fn last_run_of_kind(pool: &Pool, kind: &str) -> Result<Option<RunRow>, DbError> {
    sqlx::query_as("SELECT id, topic_id, state, folders, created, finished, kind FROM sort_runs WHERE kind = ? ORDER BY id DESC LIMIT 1").bind(kind).fetch_optional(pool).await
}

pub async fn last_accepted_ms(pool: &Pool) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar::<_, Option<i64>>("SELECT MAX(decided) FROM sort_proposals WHERE state = 'accepted'").fetch_one(pool).await?.unwrap_or(0))
}

pub async fn topics_with_proposals(pool: &Pool) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT DISTINCT topic_id FROM sort_proposals WHERE topic_id IS NOT NULL").fetch_all(pool).await
}

pub async fn has_proposal(pool: &Pool, topic_id: i64, action: &str, target: Option<&str>) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sort_proposals WHERE topic_id = ? AND action = ? AND COALESCE(target, '') = COALESCE(?, '')").bind(topic_id).bind(action).bind(target).fetch_one(pool).await? > 0)
}

pub async fn run_of_topic(pool: &Pool, topic_id: i64) -> Result<Option<RunRow>, DbError> {
    sqlx::query_as("SELECT id, topic_id, state, folders, created, finished, kind FROM sort_runs WHERE topic_id = ? ORDER BY id DESC LIMIT 1").bind(topic_id).fetch_optional(pool).await
}

pub async fn runs(pool: &Pool) -> Result<Vec<RunRow>, DbError> {
    sqlx::query_as("SELECT id, topic_id, state, folders, created, finished, kind FROM sort_runs ORDER BY id DESC LIMIT 20").fetch_all(pool).await
}

pub async fn finish_run(pool: &Pool, id: i64, state: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE sort_runs SET state = ?, finished = ? WHERE id = ?").bind(state).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn upsert_proposal(pool: &Pool, run_id: i64, topic_id: i64, action: &str, target: Option<&str>, reason: &str, now: i64) -> Result<i64, DbError> {
    sqlx::query(
        "INSERT INTO sort_proposals (run_id, topic_id, action, target, reason, created) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(run_id, topic_id) WHERE subject = 'topic' DO UPDATE SET action = excluded.action, target = excluded.target, reason = excluded.reason WHERE state = 'pending'",
    )
    .bind(run_id)
    .bind(topic_id)
    .bind(action)
    .bind(target)
    .bind(reason)
    .bind(now)
    .execute(pool)
    .await?;
    sqlx::query_scalar("SELECT id FROM sort_proposals WHERE subject = 'topic' AND run_id = ? AND topic_id = ?").bind(run_id).bind(topic_id).fetch_one(pool).await
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_group_proposal(pool: &Pool, run_id: i64, group_key: &str, transcript_ids: Option<&str>, action: &str, target: Option<&str>, topic_state: Option<&str>, reason: &str, now: i64) -> Result<i64, DbError> {
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM sort_proposals WHERE subject = 'session_group' AND run_id = ? AND group_key = ? AND COALESCE(transcript_ids, '') = COALESCE(?, '')").bind(run_id).bind(group_key).bind(transcript_ids).fetch_optional(pool).await?;
    if let Some(id) = existing {
        sqlx::query("UPDATE sort_proposals SET action = ?, target = ?, topic_state = ?, reason = ? WHERE id = ? AND state = 'pending'").bind(action).bind(target).bind(topic_state).bind(reason).bind(id).execute(pool).await?;
        return Ok(id);
    }
    Ok(sqlx::query("INSERT INTO sort_proposals (run_id, subject, group_key, transcript_ids, topic_state, action, target, reason, created) VALUES (?, 'session_group', ?, ?, ?, ?, ?, ?, ?)")
        .bind(run_id)
        .bind(group_key)
        .bind(transcript_ids)
        .bind(topic_state)
        .bind(action)
        .bind(target)
        .bind(reason)
        .bind(now)
        .execute(pool)
        .await?
        .last_insert_rowid())
}

pub async fn pending_of_run(pool: &Pool, run_id: Option<i64>) -> Result<Vec<ProposalRow>, DbError> {
    sqlx::query_as("SELECT id, run_id, topic_id, subject, group_key, transcript_ids, topic_state, action, target, reason, state, applied_note, created, decided FROM sort_proposals WHERE state = 'pending' AND (?1 IS NULL OR run_id = ?1) ORDER BY id").bind(run_id).fetch_all(pool).await
}

pub async fn first_user_of_topic(pool: &Pool, topic_id: i64, limit: i64) -> Result<Vec<String>, DbError> {
    let rows: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT first_user FROM transcripts
         WHERE parent_id IS NULL AND state IN ('linked', 'unsorted') AND first_user IS NOT NULL
           AND (topic_id = ?1 OR start_cwd IN (SELECT path FROM topic_folders WHERE topic_id = ?1 UNION SELECT folder FROM topics WHERE id = ?1))
         ORDER BY started DESC, id DESC LIMIT ?2",
    )
    .bind(topic_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().flatten().filter_map(|j| serde_json::from_str::<Vec<String>>(&j).ok()).filter_map(|v| v.into_iter().next()).collect())
}

pub async fn list(pool: &Pool, state: Option<&str>) -> Result<Vec<ProposalRow>, DbError> {
    sqlx::query_as("SELECT id, run_id, topic_id, subject, group_key, transcript_ids, topic_state, action, target, reason, state, applied_note, created, decided FROM sort_proposals WHERE (?1 IS NULL OR state = ?1) ORDER BY id").bind(state).fetch_all(pool).await
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<ProposalRow>, DbError> {
    sqlx::query_as("SELECT id, run_id, topic_id, subject, group_key, transcript_ids, topic_state, action, target, reason, state, applied_note, created, decided FROM sort_proposals WHERE id = ?").bind(id).fetch_optional(pool).await
}

pub async fn decide(pool: &Pool, id: i64, state: &str, action: &str, target: Option<&str>, note: Option<&str>, now: i64) -> Result<bool, DbError> {
    Ok(sqlx::query("UPDATE sort_proposals SET state = ?, action = ?, target = ?, applied_note = ?, decided = ? WHERE id = ? AND state = 'pending'").bind(state).bind(action).bind(target).bind(note).bind(now).bind(id).execute(pool).await?.rows_affected() == 1)
}

#[derive(Clone, Debug, Serialize, Deserialize, FromRow)]
pub struct ThreadSnap {
    pub id: i64,
    pub topic_id: i64,
    pub parent_thread_id: Option<i64>,
    pub state: String,
    pub depth: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, FromRow)]
pub struct EventSnap {
    pub id: i64,
    pub thread_id: i64,
    pub seq: i64,
}

pub async fn thread_snaps(pool: &Pool, topic_id: i64) -> Result<Vec<ThreadSnap>, DbError> {
    sqlx::query_as("SELECT id, topic_id, parent_thread_id, state, depth FROM threads WHERE topic_id = ? ORDER BY id").bind(topic_id).fetch_all(pool).await
}

pub async fn event_snaps(pool: &Pool, thread_ids: &[i64]) -> Result<Vec<EventSnap>, DbError> {
    let mut out = Vec::new();
    for t in thread_ids {
        out.extend(sqlx::query_as::<_, EventSnap>("SELECT id, thread_id, seq FROM events WHERE thread_id = ? ORDER BY id").bind(t).fetch_all(pool).await?);
    }
    Ok(out)
}

pub async fn item_ids_of_topic(pool: &Pool, topic_id: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM items WHERE topic_id = ? ORDER BY id").bind(topic_id).fetch_all(pool).await
}

pub async fn item_ids_of_thread(pool: &Pool, thread_id: i64) -> Result<Vec<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM items WHERE thread_id = ? ORDER BY id").bind(thread_id).fetch_all(pool).await
}

pub async fn count_events(pool: &Pool, thread_ids: &[i64]) -> Result<i64, DbError> {
    let mut n = 0;
    for t in thread_ids {
        n += sqlx::query_scalar::<_, i64>("SELECT count(*) FROM events WHERE thread_id = ?").bind(t).fetch_one(pool).await?;
    }
    Ok(n)
}

pub async fn move_items(pool: &Pool, from_topic: i64, to_topic: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE items SET topic_id = ? WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(pool).await?;
    Ok(())
}

pub async fn restore_threads(pool: &Pool, snaps: &[ThreadSnap]) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    for t in snaps {
        sqlx::query("UPDATE threads SET topic_id = ?, parent_thread_id = ?, state = ?, depth = ? WHERE id = ?").bind(t.topic_id).bind(t.parent_thread_id).bind(&t.state).bind(t.depth).bind(t.id).execute(&mut *tx).await?;
        sqlx::query("UPDATE events_fts SET topic_id = ? WHERE thread_id = ?").bind(t.topic_id).bind(t.id).execute(&mut *tx).await?;
    }
    tx.commit().await
}

pub async fn restore_items(pool: &Pool, ids: &[i64], topic_id: i64) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    for id in ids {
        sqlx::query("UPDATE items SET topic_id = ? WHERE id = ?").bind(topic_id).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await
}

pub async fn restore_events(pool: &Pool, snaps: &[EventSnap], topic_of_thread: &std::collections::HashMap<i64, i64>) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    for e in snaps {
        sqlx::query("UPDATE events SET seq = -id WHERE id = ?").bind(e.id).execute(&mut *tx).await?;
    }
    for e in snaps {
        sqlx::query("UPDATE events SET thread_id = ?, seq = ? WHERE id = ?").bind(e.thread_id).bind(e.seq).bind(e.id).execute(&mut *tx).await?;
        if let Some(topic) = topic_of_thread.get(&e.thread_id) {
            sqlx::query("UPDATE events_fts SET thread_id = ?, topic_id = ? WHERE rowid = ?").bind(e.thread_id).bind(topic).bind(e.id).execute(&mut *tx).await?;
        }
    }
    tx.commit().await
}

pub async fn move_threads(pool: &Pool, from_topic: i64, to_topic: i64) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE threads SET topic_id = ?, parent_thread_id = NULL, depth = 0 WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(&mut *tx).await?;
    sqlx::query("UPDATE events_fts SET topic_id = ? WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(&mut *tx).await?;
    sqlx::query("UPDATE items SET topic_id = ? WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(&mut *tx).await?;
    sqlx::query("UPDATE transcripts SET topic_id = ? WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn merge_threads(pool: &Pool, from_threads: &[i64], into_thread: i64, into_topic: i64) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    merge_threads_in(&mut tx, from_threads, into_thread, into_topic).await?;
    tx.commit().await
}

pub async fn merge_threads_in(tx: &mut sqlx::SqliteConnection, from_threads: &[i64], into_thread: i64, into_topic: i64) -> Result<(), DbError> {
    let mut ids: Vec<(i64, i64, i64)> = Vec::new();
    for t in from_threads.iter().chain(std::iter::once(&into_thread)) {
        let rows: Vec<(i64, i64, i64)> = sqlx::query_as("SELECT id, ts, seq FROM events WHERE thread_id = ?").bind(t).fetch_all(&mut *tx).await?;
        ids.extend(rows);
    }
    ids.sort_by_key(|(id, ts, _)| (*ts, *id));
    for (id, _, _) in &ids {
        sqlx::query("UPDATE events SET seq = -id WHERE id = ?").bind(id).execute(&mut *tx).await?;
    }
    for (n, (id, _, _)) in ids.iter().enumerate() {
        sqlx::query("UPDATE events SET thread_id = ?, seq = ? WHERE id = ?").bind(into_thread).bind(n as i64 + 1).bind(id).execute(&mut *tx).await?;
        sqlx::query("UPDATE events_fts SET thread_id = ?, topic_id = ? WHERE rowid = ?").bind(into_thread).bind(into_topic).bind(id).execute(&mut *tx).await?;
    }
    for t in from_threads {
        sqlx::query("UPDATE transcripts SET thread_id = ?, topic_id = ? WHERE thread_id = ?").bind(into_thread).bind(into_topic).bind(t).execute(&mut *tx).await?;
        sqlx::query("UPDATE threads SET state = 'done' WHERE id = ?").bind(t).execute(&mut *tx).await?;
    }
    Ok(())
}

pub struct MergeWrite<'a> {
    pub from_topic: i64,
    pub from_threads: &'a [i64],
    pub into_thread: i64,
    pub into_topic: i64,
    pub applied: super::agent::NewApplied<'a>,
}

pub async fn merge_topic(pool: &Pool, m: &MergeWrite<'_>) -> Result<i64, DbError> {
    let mut tx = pool.begin().await?;
    merge_threads_in(&mut tx, m.from_threads, m.into_thread, m.into_topic).await?;
    sqlx::query("UPDATE items SET topic_id = ? WHERE topic_id = ?").bind(m.into_topic).bind(m.from_topic).execute(&mut *tx).await?;
    sqlx::query("UPDATE topics SET moved_to_thread = ? WHERE id = ?").bind(m.into_thread).bind(m.from_topic).execute(&mut *tx).await?;
    super::slots::hand_over_in(&mut tx, m.from_topic, m.into_topic).await?;
    sqlx::query("UPDATE topics SET state = 'archived', updated = ? WHERE id = ?").bind(m.applied.now).bind(m.from_topic).execute(&mut *tx).await?;
    let id = super::agent::insert_applied_in(&mut tx, &m.applied).await?;
    tx.commit().await?;
    Ok(id)
}
