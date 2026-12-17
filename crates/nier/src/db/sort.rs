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
    let mut tx = super::begin_write(pool).await?;
    for t in snaps {
        sqlx::query("UPDATE threads SET topic_id = ?, parent_thread_id = ?, state = ?, depth = ? WHERE id = ?").bind(t.topic_id).bind(t.parent_thread_id).bind(&t.state).bind(t.depth).bind(t.id).execute(&mut *tx).await?;
        sqlx::query("UPDATE events_fts SET topic_id = ? WHERE thread_id = ?").bind(t.topic_id).bind(t.id).execute(&mut *tx).await?;
    }
    tx.commit().await
}

pub async fn restore_items(pool: &Pool, ids: &[i64], topic_id: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    for id in ids {
        sqlx::query("UPDATE items SET topic_id = ? WHERE id = ?").bind(topic_id).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await
}

pub async fn restore_events(pool: &Pool, snaps: &[EventSnap], topic_of_thread: &std::collections::HashMap<i64, i64>) -> Result<(), DbError> {
    let rows = json_list(snaps.iter().map(|e| format!("[{},{},{},{}]", e.id, e.thread_id, e.seq, topic_of_thread.get(&e.thread_id).map_or("null".to_string(), |t| t.to_string()))));
    let mut tx = super::begin_write(pool).await?;
    sqlx::query("UPDATE events SET seq = -events.id FROM json_each(?) AS r WHERE events.id = r.value ->> 0").bind(&rows).execute(&mut *tx).await?;
    sqlx::query("UPDATE events SET thread_id = r.value ->> 1, seq = r.value ->> 2 FROM json_each(?) AS r WHERE events.id = r.value ->> 0").bind(&rows).execute(&mut *tx).await?;
    sqlx::query("UPDATE events_fts SET thread_id = r.value ->> 1, topic_id = r.value ->> 3 FROM json_each(?) AS r WHERE events_fts.rowid = r.value ->> 0 AND r.value ->> 3 IS NOT NULL").bind(&rows).execute(&mut *tx).await?;
    tx.commit().await
}

fn json_list(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(","))
}

pub async fn move_threads(pool: &Pool, from_topic: i64, to_topic: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    sqlx::query("UPDATE threads SET topic_id = ?, parent_thread_id = NULL, depth = 0 WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(&mut *tx).await?;
    sqlx::query("UPDATE events_fts SET topic_id = ? WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(&mut *tx).await?;
    sqlx::query("UPDATE items SET topic_id = ? WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(&mut *tx).await?;
    sqlx::query("UPDATE transcripts SET topic_id = ? WHERE topic_id = ?").bind(to_topic).bind(from_topic).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn merge_threads(pool: &Pool, from_threads: &[i64], into_thread: i64, into_topic: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    merge_threads_in(&mut tx, from_threads, into_thread, into_topic).await?;
    tx.commit().await
}

pub async fn merge_threads_in(tx: &mut sqlx::SqliteConnection, from_threads: &[i64], into_thread: i64, into_topic: i64) -> Result<(), DbError> {
    let threads = json_list(from_threads.iter().chain(std::iter::once(&into_thread)).map(|t| t.to_string()));
    let mut ids: Vec<(i64, i64)> = sqlx::query_as("SELECT id, ts FROM events WHERE thread_id IN (SELECT value FROM json_each(?))").bind(&threads).fetch_all(&mut *tx).await?;
    ids.sort_by_key(|(id, ts)| (*ts, *id));
    let order = json_list(ids.iter().map(|(id, _)| id.to_string()));
    sqlx::query("UPDATE events SET seq = -events.id FROM json_each(?) AS n WHERE events.id = n.value").bind(&order).execute(&mut *tx).await?;
    sqlx::query("UPDATE events SET thread_id = ?1, seq = n.key + 1 FROM json_each(?2) AS n WHERE events.id = n.value").bind(into_thread).bind(&order).execute(&mut *tx).await?;
    sqlx::query("UPDATE events_fts SET thread_id = ?1, topic_id = ?2 FROM json_each(?3) AS n WHERE events_fts.rowid = n.value AND (events_fts.thread_id IS NOT ?1 OR events_fts.topic_id IS NOT ?2)").bind(into_thread).bind(into_topic).bind(&order).execute(&mut *tx).await?;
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
    let mut tx = super::begin_write(pool).await?;
    merge_threads_in(&mut tx, m.from_threads, m.into_thread, m.into_topic).await?;
    sqlx::query("UPDATE items SET topic_id = ? WHERE topic_id = ?").bind(m.into_topic).bind(m.from_topic).execute(&mut *tx).await?;
    sqlx::query("UPDATE topics SET moved_to_thread = ? WHERE id = ?").bind(m.into_thread).bind(m.from_topic).execute(&mut *tx).await?;
    super::slots::hand_over_in(&mut tx, m.from_topic, m.into_topic).await?;
    sqlx::query("UPDATE topics SET state = 'archived', updated = ? WHERE id = ?").bind(m.applied.now).bind(m.from_topic).execute(&mut *tx).await?;
    let id = super::agent::insert_applied_in(&mut tx, &m.applied).await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn range_events(pool: &Pool, thread_id: i64, from_event: i64, to_event: Option<i64>) -> Result<Vec<EventSnap>, DbError> {
    sqlx::query_as(
        "SELECT id, thread_id, seq FROM events WHERE thread_id = ?1 AND transcript_id IS NULL
           AND seq >= (SELECT seq FROM events WHERE id = ?2 AND thread_id = ?1)
           AND seq <= COALESCE((SELECT seq FROM events WHERE id = ?3 AND thread_id = ?1), (SELECT MAX(seq) FROM events WHERE thread_id = ?1))
         ORDER BY seq",
    )
    .bind(thread_id)
    .bind(from_event)
    .bind(to_event)
    .fetch_all(pool)
    .await
}

pub async fn read_seq(pool: &Pool, thread_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT read_seq FROM threads WHERE id = ?").bind(thread_id).fetch_one(pool).await
}

pub async fn max_seq(pool: &Pool, thread_id: i64) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) FROM events WHERE thread_id = ?").bind(thread_id).fetch_one(pool).await
}

pub async fn max_seq_of(pool: &Pool, thread_id: i64, event_ids: &[i64]) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT MAX(seq) FROM events WHERE thread_id = ? AND id IN (SELECT value FROM json_each(?))").bind(thread_id).bind(serde_json::to_string(event_ids).expect("ids serialise")).fetch_one(pool).await
}

pub async fn seqs_taken(pool: &Pool, thread_id: i64, events: &[EventSnap]) -> Result<bool, DbError> {
    for e in events {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND seq = ? AND id <> ? AND internal = 0").bind(thread_id).bind(e.seq).bind(e.id).fetch_one(pool).await?;
        if n > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

pub struct SplitPartRows {
    pub name: String,
    pub goal: Option<String>,
    pub threads: Vec<i64>,
    pub range: Vec<i64>,
}

pub struct SplitMade {
    pub topic_id: i64,
    pub folder: String,
    pub open_thread: i64,
    pub created_threads: Vec<i64>,
    pub range_thread: Option<i64>,
}

async fn move_thread_in(tx: &mut sqlx::SqliteConnection, thread_id: i64, to_topic: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE threads SET parent_thread_id = NULL, depth = 0 WHERE parent_thread_id = ?").bind(thread_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE threads SET topic_id = ?, parent_thread_id = NULL, depth = 0 WHERE id = ?").bind(to_topic).bind(thread_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE events_fts SET topic_id = ? WHERE thread_id = ?").bind(to_topic).bind(thread_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE items SET topic_id = ? WHERE thread_id = ?").bind(to_topic).bind(thread_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE transcripts SET topic_id = ? WHERE thread_id = ?").bind(to_topic).bind(thread_id).execute(&mut *tx).await?;
    Ok(())
}

async fn insert_thread_in(tx: &mut sqlx::SqliteConnection, topic_id: i64, title: &str, engine: &str, now: i64) -> Result<i64, DbError> {
    Ok(sqlx::query("INSERT INTO threads (topic_id, parent_thread_id, title, depth, engine, created) VALUES (?, NULL, ?, 0, ?, ?)").bind(topic_id).bind(title).bind(engine).bind(now).execute(&mut *tx).await?.last_insert_rowid())
}

pub async fn split_apply(pool: &Pool, source: i64, range_from: &[i64], parts: &[SplitPartRows], topics_dir: &std::path::Path, perm_mode: &str, now: i64) -> Result<(Vec<SplitMade>, bool), DbError> {
    let mut tx = super::begin_write(pool).await?;
    let mut made = Vec::new();
    let source_engine: String = sqlx::query_scalar("SELECT default_engine FROM topics WHERE id = ?").bind(source).fetch_one(&mut *tx).await?;
    for p in parts {
        let id = sqlx::query("INSERT INTO topics (name, kind, folder, goal, perm_mode, default_engine, created, updated) VALUES (?, 'task', '', ?, ?, ?, ?, ?)").bind(&p.name).bind(&p.goal).bind(perm_mode).bind(&source_engine).bind(now).bind(now).execute(&mut *tx).await?.last_insert_rowid();
        let folder = topics_dir.join(id.to_string()).to_string_lossy().into_owned();
        sqlx::query("UPDATE topics SET folder = ? WHERE id = ?").bind(&folder).bind(id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'current')").bind(id).bind(&folder).execute(&mut *tx).await?;
        for t in &p.threads {
            move_thread_in(&mut tx, *t, id).await?;
        }
        let mut created_threads = Vec::new();
        let mut range_thread = None;
        if !p.range.is_empty() {
            let range_engine: String = sqlx::query_scalar("SELECT t.engine FROM events e JOIN threads t ON t.id = e.thread_id WHERE e.id = ?").bind(p.range[0]).fetch_one(&mut *tx).await?;
            let nt = insert_thread_in(&mut tx, id, &p.name, &range_engine, now).await?;
            for (n, e) in p.range.iter().enumerate() {
                sqlx::query("UPDATE events SET thread_id = ?, seq = ? WHERE id = ?").bind(nt).bind(n as i64 + 1).bind(e).execute(&mut *tx).await?;
                sqlx::query("UPDATE events_fts SET thread_id = ?, topic_id = ? WHERE rowid = ?").bind(nt).bind(id).bind(e).execute(&mut *tx).await?;
            }
            sqlx::query("UPDATE threads SET read_seq = ? WHERE id = ?").bind(p.range.len() as i64).bind(nt).execute(&mut *tx).await?;
            created_threads.push(nt);
            range_thread = Some(nt);
        }
        let open_thread = match range_thread.or(p.threads.first().copied()) {
            Some(t) => t,
            None => {
                let t = insert_thread_in(&mut tx, id, &p.name, &source_engine, now).await?;
                created_threads.push(t);
                t
            }
        };
        made.push(SplitMade { topic_id: id, folder, open_thread, created_threads, range_thread });
    }
    for t in range_from {
        sqlx::query("UPDATE threads SET read_seq = MIN(read_seq, (SELECT COALESCE(MAX(seq), 0) FROM events WHERE thread_id = ?1)) WHERE id = ?1").bind(t).execute(&mut *tx).await?;
    }
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM threads WHERE topic_id = ?").bind(source).fetch_one(&mut *tx).await?;
    let emptied = left == 0;
    if emptied && let Some(first) = made.first() {
        sqlx::query("UPDATE topics SET state = 'archived', moved_to_thread = ?, updated = ? WHERE id = ?").bind(first.open_thread).bind(now).bind(source).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok((made, emptied))
}

pub struct SplitUndo<'a> {
    pub source: i64,
    pub source_state: &'a str,
    pub moved: &'a [i64],
    pub threads: &'a [ThreadSnap],
    pub events: &'a [EventSnap],
    pub read_seqs: &'a [(i64, i64)],
    pub created_threads: &'a [i64],
    pub created_topics: &'a [i64],
}

async fn put_events_back_in(tx: &mut sqlx::SqliteConnection, events: &[EventSnap], topic_id: i64) -> Result<(), DbError> {
    for e in events {
        sqlx::query("UPDATE events SET seq = -id WHERE id = ?").bind(e.id).execute(&mut *tx).await?;
    }
    let mut displaced = Vec::new();
    for e in events {
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM events WHERE thread_id = ? AND seq = ? AND id <> ? AND internal = 1").bind(e.thread_id).bind(e.seq).bind(e.id).fetch_all(&mut *tx).await?;
        for id in ids {
            sqlx::query("UPDATE events SET seq = -id WHERE id = ?").bind(id).execute(&mut *tx).await?;
            displaced.push(id);
        }
    }
    for e in events {
        sqlx::query("UPDATE events SET thread_id = ?, seq = ? WHERE id = ?").bind(e.thread_id).bind(e.seq).bind(e.id).execute(&mut *tx).await?;
        sqlx::query("UPDATE events_fts SET thread_id = ?, topic_id = ? WHERE rowid = ?").bind(e.thread_id).bind(topic_id).bind(e.id).execute(&mut *tx).await?;
    }
    displaced.sort();
    for id in displaced {
        sqlx::query("UPDATE events SET seq = (SELECT MAX(seq) FROM events AS other WHERE other.thread_id = events.thread_id) + 1 WHERE id = ?").bind(id).execute(&mut *tx).await?;
    }
    Ok(())
}

pub async fn split_undo(pool: &Pool, u: &SplitUndo<'_>, now: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    for t in u.moved {
        move_thread_in(&mut tx, *t, u.source).await?;
    }
    for t in u.threads {
        sqlx::query("UPDATE threads SET topic_id = ?, parent_thread_id = ?, state = ?, depth = ? WHERE id = ?").bind(t.topic_id).bind(t.parent_thread_id).bind(&t.state).bind(t.depth).bind(t.id).execute(&mut *tx).await?;
    }
    put_events_back_in(&mut tx, u.events, u.source).await?;
    for (thread, seq) in u.read_seqs {
        sqlx::query("UPDATE threads SET read_seq = MAX(read_seq, ?) WHERE id = ?").bind(seq).bind(thread).execute(&mut *tx).await?;
    }
    for t in u.created_threads {
        sqlx::query("UPDATE threads SET state = 'done' WHERE id = ?").bind(t).execute(&mut *tx).await?;
    }
    for t in u.created_topics {
        sqlx::query("UPDATE topics SET state = 'archived', updated = ? WHERE id = ?").bind(now).bind(t).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE topics SET state = ?, moved_to_thread = NULL, updated = ? WHERE id = ?").bind(u.source_state).bind(now).bind(u.source).execute(&mut *tx).await?;
    tx.commit().await
}

#[derive(Clone, Debug, Serialize, Deserialize, FromRow)]
pub struct ItemSnap {
    pub id: i64,
    pub thread_id: Option<i64>,
    pub topic_id: Option<i64>,
}

pub async fn item_snaps_of_events(pool: &Pool, thread_id: i64, event_ids: &[i64]) -> Result<Vec<ItemSnap>, DbError> {
    let ids = json_list(event_ids.iter().map(|e| e.to_string()));
    sqlx::query_as("SELECT id, thread_id, topic_id FROM items WHERE thread_id = ? AND event_id IN (SELECT value FROM json_each(?)) ORDER BY id").bind(thread_id).bind(ids).fetch_all(pool).await
}

pub async fn has_messages_after(pool: &Pool, thread_id: i64, seq: i64) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM events WHERE thread_id = ? AND seq > ? AND internal = 0 AND transcript_id IS NULL)").bind(thread_id).bind(seq).fetch_one(pool).await
}

pub async fn holds_reset(pool: &Pool, event_ids: &[i64]) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM events WHERE id IN (SELECT value FROM json_each(?)) AND kind = 'marker' AND json_extract(body_json, '$.kind') IN ('clear', 'rewind'))").bind(serde_json::to_string(event_ids).expect("ids serialise")).fetch_one(pool).await
}

pub async fn keeps_a_message(pool: &Pool, thread_id: i64, event_ids: &[i64]) -> Result<bool, DbError> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM events WHERE thread_id = ? AND transcript_id IS NULL AND internal = 0 AND kind IN ('user_text', 'assistant_text') AND id NOT IN (SELECT value FROM json_each(?)))").bind(thread_id).bind(serde_json::to_string(event_ids).expect("ids serialise")).fetch_one(pool).await
}

async fn insert_move_mark_in(tx: &mut sqlx::SqliteConnection, thread_id: i64, body: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal) VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE thread_id = ?1), ?2, 'marker', 'system', ?3, 1)").bind(thread_id).bind(now).bind(body).execute(&mut *tx).await?;
    Ok(())
}

pub struct EventsMove<'a> {
    pub source_thread: i64,
    pub target_thread: i64,
    pub target_topic: i64,
    pub events: &'a [EventSnap],
    pub items: &'a [i64],
    pub unarchive: bool,
    pub read_count: i64,
    pub target_was_read: bool,
    pub source_mark: &'a str,
    pub target_mark: &'a str,
    pub now: i64,
    pub applied: super::agent::NewApplied<'a>,
}

pub async fn move_events(pool: &Pool, m: &EventsMove<'_>) -> Result<Option<i64>, DbError> {
    let mut tx = super::begin_write(pool).await?;
    let first: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE thread_id = ?").bind(m.target_thread).fetch_one(&mut *tx).await?;
    for (n, e) in m.events.iter().enumerate() {
        let moved = sqlx::query("UPDATE events SET thread_id = ?, seq = ? WHERE id = ? AND thread_id = ? AND seq = ?").bind(m.target_thread).bind(first + n as i64).bind(e.id).bind(m.source_thread).bind(e.seq).execute(&mut *tx).await?;
        if moved.rows_affected() != 1 {
            return Ok(None);
        }
        sqlx::query("UPDATE events_fts SET thread_id = ?, topic_id = ? WHERE rowid = ?").bind(m.target_thread).bind(m.target_topic).bind(e.id).execute(&mut *tx).await?;
    }
    for i in m.items {
        sqlx::query("UPDATE items SET thread_id = ?, topic_id = ? WHERE id = ?").bind(m.target_thread).bind(m.target_topic).bind(i).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE threads SET read_seq = MIN(read_seq, (SELECT COALESCE(MAX(seq), 0) FROM events WHERE thread_id = ?1)) WHERE id = ?1").bind(m.source_thread).execute(&mut *tx).await?;
    sqlx::query("UPDATE threads SET read_seq = ?2 WHERE id = ?1 AND ?3").bind(m.target_thread).bind(first - 1 + m.read_count).bind(m.target_was_read).execute(&mut *tx).await?;
    if m.unarchive {
        sqlx::query("UPDATE threads SET archived = 0 WHERE id = ?").bind(m.target_thread).execute(&mut *tx).await?;
    }
    insert_move_mark_in(&mut tx, m.source_thread, m.source_mark, m.now).await?;
    insert_move_mark_in(&mut tx, m.target_thread, m.target_mark, m.now).await?;
    let id = super::agent::insert_applied_in(&mut tx, &m.applied).await?;
    tx.commit().await?;
    Ok(Some(id))
}

pub struct EventsBack<'a> {
    pub source_topic: i64,
    pub source_thread: i64,
    pub source_read_seq: i64,
    pub target_thread: i64,
    pub target_read_seq: i64,
    pub rearchive: bool,
    pub events: &'a [EventSnap],
    pub items: &'a [ItemSnap],
    pub source_mark: &'a str,
    pub target_mark: &'a str,
    pub now: i64,
}

pub async fn move_events_undo(pool: &Pool, b: &EventsBack<'_>) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    put_events_back_in(&mut tx, b.events, b.source_topic).await?;
    for i in b.items {
        sqlx::query("UPDATE items SET thread_id = ?, topic_id = ? WHERE id = ?").bind(i.thread_id).bind(i.topic_id).bind(i.id).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE threads SET read_seq = MAX(read_seq, ?) WHERE id = ?").bind(b.source_read_seq).bind(b.source_thread).execute(&mut *tx).await?;
    sqlx::query("UPDATE threads SET read_seq = MIN(read_seq, ?) WHERE id = ?").bind(b.target_read_seq).bind(b.target_thread).execute(&mut *tx).await?;
    if b.rearchive {
        sqlx::query("UPDATE threads SET archived = 1 WHERE id = ?").bind(b.target_thread).execute(&mut *tx).await?;
    }
    insert_move_mark_in(&mut tx, b.source_thread, b.source_mark, b.now).await?;
    insert_move_mark_in(&mut tx, b.target_thread, b.target_mark, b.now).await?;
    tx.commit().await
}
