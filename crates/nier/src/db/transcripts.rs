use super::{DbError, Pool};
use serde::Serialize;
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct TranscriptRow {
    pub id: i64,
    pub engine: String,
    pub session_id: String,
    pub agent_id: String,
    pub parent_id: Option<i64>,
    pub path: String,
    pub start_cwd: Option<String>,
    pub origin: String,
    pub state: String,
    pub cull_reason: Option<String>,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub started: i64,
    pub ended: Option<i64>,
    pub title: Option<String>,
    pub user_msgs: i64,
    pub bytes: i64,
    pub first_user: Option<String>,
    pub imported_offset: i64,
    pub scanned: i64,
}

#[derive(Clone, Debug)]
pub struct NewTranscript {
    pub engine: String,
    pub session_id: String,
    pub agent_id: String,
    pub parent_id: Option<i64>,
    pub path: String,
    pub start_cwd: Option<String>,
    pub origin: String,
    pub state: String,
    pub cull_reason: Option<String>,
    pub topic_id: Option<i64>,
    pub thread_id: Option<i64>,
    pub started: i64,
    pub ended: Option<i64>,
    pub title: Option<String>,
    pub user_msgs: i64,
    pub bytes: i64,
    pub first_user: Option<String>,
    pub scanned: i64,
}

#[derive(Clone, Debug, Serialize, FromRow, ToSchema)]
pub struct UnsortedGroup {
    pub start_cwd: Option<String>,
    pub sessions: i64,
    pub first_started: i64,
    pub last_started: i64,
}

macro_rules! transcript_select {
    ($tail:literal) => {
        concat!(
            "SELECT id, engine, session_id, agent_id, parent_id, path, start_cwd, origin, state, cull_reason, topic_id, thread_id, started, ended, title, user_msgs, bytes, first_user, imported_offset, scanned FROM transcripts ",
            $tail
        )
    };
}

pub async fn get(pool: &Pool, id: i64) -> Result<Option<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("WHERE id = ?")).bind(id).fetch_optional(pool).await
}

pub async fn find(pool: &Pool, engine: &str, session_id: &str, agent_id: &str) -> Result<Option<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("WHERE engine = ? AND session_id = ? AND agent_id = ?")).bind(engine).bind(session_id).bind(agent_id).fetch_optional(pool).await
}

pub async fn upsert(pool: &Pool, n: &NewTranscript) -> Result<TranscriptRow, DbError> {
    sqlx::query(
        "INSERT INTO transcripts (engine, session_id, agent_id, parent_id, path, start_cwd, origin, state, cull_reason, topic_id, thread_id, started, ended, title, user_msgs, bytes, first_user, scanned, culled_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(engine, session_id, agent_id) DO UPDATE SET
           path = excluded.path, ended = excluded.ended, bytes = excluded.bytes, scanned = excluded.scanned,
           parent_id = COALESCE(transcripts.parent_id, excluded.parent_id),
           start_cwd = COALESCE(excluded.start_cwd, transcripts.start_cwd),
           title = COALESCE(excluded.title, transcripts.title),
           user_msgs = excluded.user_msgs,
           first_user = excluded.first_user",
    )
    .bind(&n.engine)
    .bind(&n.session_id)
    .bind(&n.agent_id)
    .bind(n.parent_id)
    .bind(&n.path)
    .bind(&n.start_cwd)
    .bind(&n.origin)
    .bind(&n.state)
    .bind(&n.cull_reason)
    .bind(n.topic_id)
    .bind(n.thread_id)
    .bind(n.started)
    .bind(n.ended)
    .bind(&n.title)
    .bind(n.user_msgs)
    .bind(n.bytes)
    .bind(&n.first_user)
    .bind(n.scanned)
    .bind(if n.state == "culled" { Some(n.scanned) } else { None })
    .execute(pool)
    .await?;
    find(pool, &n.engine, &n.session_id, &n.agent_id).await?.ok_or(DbError::RowNotFound)
}

pub async fn upsert_nier(pool: &Pool, engine: &str, session_id: &str, topic_id: i64, thread_id: i64, start_cwd: &str, now: i64) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO transcripts (engine, session_id, agent_id, path, start_cwd, origin, state, topic_id, thread_id, started, scanned)
         VALUES (?, ?, '', '', ?, 'nier', 'linked', ?, ?, ?, ?)
         ON CONFLICT(engine, session_id, agent_id) DO UPDATE SET
           origin = 'nier', state = 'linked', cull_reason = NULL, culled_at = NULL, culled_by = NULL, topic_id = excluded.topic_id, thread_id = excluded.thread_id,
           start_cwd = COALESCE(transcripts.start_cwd, excluded.start_cwd)",
    )
    .bind(engine)
    .bind(session_id)
    .bind(start_cwd)
    .bind(topic_id)
    .bind(thread_id)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn touch_seen(pool: &Pool, id: i64, path: &str, bytes: i64, ended: Option<i64>, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE transcripts SET path = ?, bytes = ?, ended = ?, scanned = ? WHERE id = ?").bind(path).bind(bytes).bind(ended).bind(now).bind(id).execute(pool).await?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Seen {
    pub id: i64,
    pub path: String,
    pub bytes: i64,
    pub ended: Option<i64>,
}

pub async fn touch_seen_many(pool: &Pool, rows: &[Seen], now: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    for r in rows {
        sqlx::query("UPDATE transcripts SET path = ?, bytes = ?, ended = ?, scanned = ? WHERE id = ?").bind(&r.path).bind(r.bytes).bind(r.ended).bind(now).bind(r.id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn set_state(pool: &Pool, id: i64, state: &str, cull_reason: Option<&str>, topic_id: Option<i64>, thread_id: Option<i64>) -> Result<(), DbError> {
    sqlx::query("UPDATE transcripts SET state = ?1, cull_reason = ?2, topic_id = ?3, thread_id = ?4, culled_at = CASE WHEN ?1 = 'culled' THEN COALESCE(culled_at, ?6) ELSE NULL END, culled_by = CASE WHEN ?1 = 'culled' THEN culled_by ELSE NULL END WHERE id = ?5")
        .bind(state)
        .bind(cull_reason)
        .bind(topic_id)
        .bind(thread_id)
        .bind(id)
        .bind(super::now_ms())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn culled_due(pool: &Pool, cutoff: i64) -> Result<Vec<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("WHERE state = 'culled' AND culled_by = 'person' AND parent_id IS NULL AND culled_at IS NOT NULL AND culled_at <= ? AND raw_deleted IS NULL AND COALESCE(cull_reason, '') <> 'mirror' ORDER BY id")).bind(cutoff).fetch_all(pool).await
}

pub async fn set_culled_by(pool: &Pool, id: i64, by: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE transcripts SET culled_by = ? WHERE id = ? AND state = 'culled'").bind(by).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn mark_raw_deleted(pool: &Pool, id: i64, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE transcripts SET raw_deleted = ?, path = '' WHERE id = ? OR parent_id = ?").bind(now).bind(id).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn raw_deleted(pool: &Pool, id: i64) -> Result<bool, DbError> {
    let v: Option<Option<i64>> = sqlx::query_scalar("SELECT raw_deleted FROM transcripts WHERE id = ?").bind(id).fetch_optional(pool).await?;
    Ok(v.flatten().is_some())
}

pub async fn culled_at(pool: &Pool, id: i64) -> Result<Option<i64>, DbError> {
    let v: Option<Option<i64>> = sqlx::query_scalar("SELECT culled_at FROM transcripts WHERE id = ?").bind(id).fetch_optional(pool).await?;
    Ok(v.flatten())
}

pub async fn set_culled_at(pool: &Pool, id: i64, at: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE transcripts SET culled_at = ? WHERE id = ?").bind(at).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn mirror_seed_end(pool: &Pool, id: i64) -> Result<Option<i64>, DbError> {
    let v: Option<Option<i64>> = sqlx::query_scalar("SELECT mirror_seed_end FROM transcripts WHERE id = ?").bind(id).fetch_optional(pool).await?;
    Ok(v.flatten())
}

pub async fn set_mirror_seed_end(pool: &Pool, id: i64, end: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE transcripts SET mirror_seed_end = ? WHERE id = ?").bind(end).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn link(pool: &Pool, id: i64, topic_id: i64, thread_id: i64) -> Result<(), DbError> {
    set_state(pool, id, "linked", None, Some(topic_id), Some(thread_id)).await
}

pub async fn clear_private(pool: &Pool, id: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE transcripts SET first_user = NULL, title = NULL WHERE id = ?").bind(id).execute(pool).await?;
    Ok(())
}

pub async fn advance_offset(pool: &Pool, id: i64, offset: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE transcripts SET imported_offset = ? WHERE id = ?").bind(offset).bind(id).execute(pool).await?;
    Ok(())
}

pub async fn list_for_thread(pool: &Pool, thread_id: i64) -> Result<Vec<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("WHERE thread_id = ? AND state = 'linked' AND parent_id IS NULL ORDER BY started, id")).bind(thread_id).fetch_all(pool).await
}

pub async fn list_by_state(pool: &Pool, state: &str, limit: i64) -> Result<Vec<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("WHERE state = ? ORDER BY started DESC, id DESC LIMIT ?")).bind(state).bind(limit).fetch_all(pool).await
}

pub async fn all(pool: &Pool) -> Result<Vec<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("ORDER BY parent_id IS NOT NULL, id")).fetch_all(pool).await
}

pub async fn children(pool: &Pool, parent_id: i64) -> Result<Vec<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("WHERE parent_id = ? ORDER BY id")).bind(parent_id).fetch_all(pool).await
}

pub async fn groups_unsorted(pool: &Pool) -> Result<Vec<UnsortedGroup>, DbError> {
    sqlx::query_as(
        "SELECT start_cwd, count(*) AS sessions, MIN(started) AS first_started, MAX(started) AS last_started
         FROM transcripts WHERE state = 'unsorted' AND parent_id IS NULL GROUP BY start_cwd ORDER BY last_started DESC",
    )
    .fetch_all(pool)
    .await
}

pub async fn unsorted_of_cwd(pool: &Pool, start_cwd: Option<&str>) -> Result<Vec<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("WHERE state = 'unsorted' AND parent_id IS NULL AND origin = 'terminal' AND start_cwd IS ?1 ORDER BY started, id")).bind(start_cwd).fetch_all(pool).await
}

pub async fn importable(pool: &Pool) -> Result<Vec<TranscriptRow>, DbError> {
    sqlx::query_as(transcript_select!("WHERE state = 'linked' AND origin = 'terminal' AND topic_id IS NOT NULL AND thread_id IS NOT NULL AND path <> '' AND imported_offset <> bytes ORDER BY id")).fetch_all(pool).await
}

pub async fn count_state(pool: &Pool, state: &str) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT count(*) FROM transcripts WHERE state = ? AND parent_id IS NULL").bind(state).fetch_one(pool).await
}

pub async fn folder_map(pool: &Pool) -> Result<Vec<(String, i64)>, DbError> {
    sqlx::query_as("SELECT path, topic_id FROM topic_folders UNION SELECT folder, id FROM topics").fetch_all(pool).await
}

pub async fn first_thread(pool: &Pool, topic_id: i64) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT id FROM threads WHERE topic_id = ? ORDER BY id LIMIT 1").bind(topic_id).fetch_optional(pool).await
}

pub async fn nier_session_thread(pool: &Pool, session_id: &str) -> Result<Option<(i64, i64)>, DbError> {
    sqlx::query_as("SELECT w.thread_id, th.topic_id FROM workers w JOIN threads th ON th.id = w.thread_id WHERE w.session_id = ? ORDER BY w.id DESC LIMIT 1").bind(session_id).fetch_optional(pool).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pool() -> (tempfile::TempDir, Pool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&dir.path().join("t.db")).await.unwrap();
        (dir, pool)
    }

    fn new(session: &str, agent: &str) -> NewTranscript {
        NewTranscript { engine: "claude-code".into(), session_id: session.into(), agent_id: agent.into(), parent_id: None, path: "/p/a.jsonl".into(), start_cwd: Some("/w".into()), origin: "terminal".into(), state: "unsorted".into(), cull_reason: None, topic_id: None, thread_id: None, started: 10, ended: Some(20), title: None, user_msgs: 2, bytes: 5000, first_user: None, scanned: 30 }
    }

    #[tokio::test]
    async fn upsert_refreshes_path_but_keeps_state_and_origin() {
        let (_d, pool) = pool().await;
        let a = upsert(&pool, &new("s1", "")).await.unwrap();
        set_state(&pool, a.id, "culled", Some("empty"), None, None).await.unwrap();
        let mut again = new("s1", "");
        again.path = "/moved/a.jsonl".into();
        again.bytes = 9000;
        again.state = "linked".into();
        again.origin = "nier".into();
        let b = upsert(&pool, &again).await.unwrap();
        assert_eq!(b.id, a.id);
        assert_eq!((b.path.as_str(), b.bytes, b.state.as_str(), b.origin.as_str(), b.cull_reason.as_deref()), ("/moved/a.jsonl", 9000, "culled", "terminal", Some("empty")));
        let sub = upsert(&pool, &new("s1", "ag1")).await.unwrap();
        assert_ne!(sub.id, a.id);
    }

    #[tokio::test]
    async fn nier_rows_are_linked_and_win_over_terminal() {
        let (_d, pool) = pool().await;
        let topic = crate::db::topics::insert_topic(&pool, "t", "task", "/f", "auto", "claude-code", 1).await.unwrap();
        let thread = crate::db::topics::insert_thread(&pool, topic.id, None, "t", 0, "claude-code", 1).await.unwrap();
        upsert(&pool, &new("s2", "")).await.unwrap();
        upsert_nier(&pool, "claude-code", "s2", topic.id, thread.id, "/f", 5).await.unwrap();
        let row = find(&pool, "claude-code", "s2", "").await.unwrap().unwrap();
        assert_eq!((row.origin.as_str(), row.state.as_str(), row.thread_id), ("nier", "linked", Some(thread.id)));
        assert_eq!(list_for_thread(&pool, thread.id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn groups_count_unsorted_by_start_cwd() {
        let (_d, pool) = pool().await;
        upsert(&pool, &new("a", "")).await.unwrap();
        upsert(&pool, &new("b", "")).await.unwrap();
        let mut other = new("c", "");
        other.start_cwd = Some("/other".into());
        upsert(&pool, &other).await.unwrap();
        let groups = groups_unsorted(&pool).await.unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups.iter().find(|g| g.start_cwd.as_deref() == Some("/w")).unwrap().sessions, 2);
    }

    #[tokio::test]
    async fn backfill_and_folder_map_cover_topics() {
        let (_d, pool) = pool().await;
        let topic = crate::db::topics::insert_topic(&pool, "t", "general", "/f", "auto", "claude-code", 1).await.unwrap();
        assert_eq!(folder_map(&pool).await.unwrap(), vec![("/f".to_string(), topic.id)]);
        assert_eq!(crate::db::topics::general_topic(&pool).await.unwrap().map(|t| t.id), Some(topic.id));
        assert_eq!(first_thread(&pool, topic.id).await.unwrap(), None);
    }
}
