use super::{DbError, Pool};
use serde::Serialize;
use sqlx::FromRow;
use utoipa::ToSchema;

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

pub async fn messages(pool: &Pool, match_expr: &str, limit: i64) -> Result<Vec<AllHit>, DbError> {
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

pub async fn topics(pool: &Pool, like_terms: &str, limit: i64) -> Result<Vec<AllHit>, DbError> {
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

pub async fn sessions(pool: &Pool, like_terms: &str, limit: i64) -> Result<Vec<AllHit>, DbError> {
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
