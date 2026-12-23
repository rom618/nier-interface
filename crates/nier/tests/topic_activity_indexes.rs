use nier::db::topics::{LAST_LINE_SQL, LAST_VISIBLE_SQL, THREAD_ACTIVITY_SQL};
use nier::db::{Pool, now_ms, topics};

const OLD_LAST_LINE: &str = "SELECT json_extract(e.body_json, '$.text') FROM events e JOIN threads t ON t.id = e.thread_id
     WHERE t.topic_id = ? AND e.transcript_id IS NULL AND e.internal = 0 AND e.rewound_at IS NULL AND e.kind IN ('user_text', 'assistant_text', 'button')
     ORDER BY e.id DESC LIMIT 1";
const OLD_THREAD_ACTIVITY: &str = "SELECT e.thread_id, MAX(e.ts) FROM events e JOIN threads t ON t.id = e.thread_id WHERE t.topic_id = ? AND e.internal = 0 AND e.kind IN ('user_text', 'assistant_text', 'button') GROUP BY e.thread_id";
const OLD_LAST_VISIBLE: &str = "SELECT MAX(e.ts) FROM events e JOIN threads t ON t.id = e.thread_id WHERE t.topic_id = ? AND e.internal = 0 AND e.kind IN ('user_text', 'assistant_text', 'button')";

struct Seeded {
    pool: Pool,
    _dir: tempfile::TempDir,
    topics: Vec<i64>,
}

#[derive(Default)]
struct Ev {
    internal: bool,
    rewound: bool,
    transcript: Option<i64>,
}

async fn put(pool: &Pool, thread: i64, seq: i64, ts: i64, kind: &str, text: &str, ev: Ev) {
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal, rewound_at, transcript_id) VALUES (?, ?, ?, ?, 'user', ?, ?, ?, ?)")
        .bind(thread)
        .bind(seq)
        .bind(ts)
        .bind(kind)
        .bind(serde_json::json!({"text": text}).to_string())
        .bind(ev.internal)
        .bind(ev.rewound.then_some(5))
        .bind(ev.transcript)
        .execute(pool)
        .await
        .unwrap();
}

async fn seeded() -> Seeded {
    let dir = tempfile::tempdir().unwrap();
    let pool = nier::db::connect(&dir.path().join("nier.db")).await.unwrap();
    let now = now_ms();
    let mut ids = Vec::new();
    let mut threads = Vec::new();
    for (name, n) in [("one", 2), ("two", 2), ("empty", 1), ("only-hidden", 1)] {
        let t = topics::insert_topic(&pool, name, "task", &format!("/t/{name}"), "auto", "claude-code", now).await.unwrap();
        let mut ts = Vec::new();
        for i in 0..n {
            ts.push(topics::insert_thread(&pool, t.id, None, &format!("{name}-{i}"), 0, "claude-code", now).await.unwrap().id);
        }
        ids.push(t.id);
        threads.push(ts);
    }
    nier::db::transcripts::upsert_nier(&pool, "claude-code", "sess", ids[0], threads[0][0], "/w", 1).await.unwrap();
    let tr: i64 = sqlx::query_scalar("SELECT id FROM transcripts").fetch_one(&pool).await.unwrap();

    let (a, b) = (threads[0][0], threads[0][1]);
    put(&pool, a, 1, 100, "user_text", "a-user", Ev::default()).await;
    put(&pool, a, 2, 200, "assistant_text", "a-assistant", Ev::default()).await;
    put(&pool, a, 3, 900, "tool_call", "a-tool", Ev::default()).await;
    put(&pool, a, 4, 950, "assistant_text", "a-internal", Ev { internal: true, ..Ev::default() }).await;
    put(&pool, a, 5, 300, "button", "a-rewound", Ev { rewound: true, ..Ev::default() }).await;
    put(&pool, a, 6, 800, "assistant_text", "a-imported", Ev { transcript: Some(tr), ..Ev::default() }).await;
    put(&pool, b, 1, 250, "user_text", "b-user", Ev::default()).await;
    put(&pool, b, 2, 150, "button", "b-button", Ev::default()).await;
    put(&pool, b, 3, 999, "tool_result", "b-tool", Ev::default()).await;
    put(&pool, b, 4, 700, "assistant_text", "b-rewound", Ev { rewound: true, ..Ev::default() }).await;

    let (c, d) = (threads[1][0], threads[1][1]);
    put(&pool, c, 1, 10, "user_text", "c-first", Ev::default()).await;
    put(&pool, d, 1, 20, "assistant_text", "d-only", Ev::default()).await;
    put(&pool, c, 2, 30, "assistant_text", "c-last", Ev::default()).await;
    put(&pool, d, 2, 5, "button", "d-old-ts-late-id", Ev { rewound: true, ..Ev::default() }).await;

    put(&pool, threads[3][0], 1, 77, "assistant_text", "hidden", Ev { internal: true, ..Ev::default() }).await;
    put(&pool, threads[3][0], 2, 78, "assistant_text", "linked", Ev { transcript: Some(tr), ..Ev::default() }).await;
    Seeded { pool, _dir: dir, topics: ids }
}

async fn plan(pool: &Pool, sql: &str) -> String {
    let rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}"))).bind(1_i64).fetch_all(pool).await.unwrap();
    rows.into_iter().map(|r| r.3).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn topic_list_queries_read_the_two_partial_indexes_and_never_events_transcript() {
    let s = seeded().await;
    for (sql, index) in [(LAST_LINE_SQL, "events_last_line"), (THREAD_ACTIVITY_SQL, "events_activity"), (LAST_VISIBLE_SQL, "events_activity")] {
        let plan = plan(&s.pool, sql).await;
        assert!(plan.contains(&format!("USING INDEX {index}")) || plan.contains(&format!("USING COVERING INDEX {index}")), "{sql}\n{plan}");
        assert!(!plan.contains("events_transcript"), "{sql}\n{plan}");
        assert!(!plan.contains("events_visible"), "{sql}\n{plan}");
    }
}

#[tokio::test]
async fn each_function_returns_what_the_old_sql_returned() {
    let s = seeded().await;
    for &t in &s.topics {
        let old_line: Option<Option<String>> = sqlx::query_scalar(sqlx::AssertSqlSafe(OLD_LAST_LINE)).bind(t).fetch_optional(&s.pool).await.unwrap();
        assert_eq!(topics::last_line(&s.pool, t).await.unwrap(), old_line.flatten(), "last_line of topic {t}");
        let mut old_activity: Vec<(i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(OLD_THREAD_ACTIVITY)).bind(t).fetch_all(&s.pool).await.unwrap();
        old_activity.sort();
        assert_eq!(topics::thread_activity(&s.pool, t).await.unwrap(), old_activity, "thread_activity of topic {t}");
        let old_last: Option<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(OLD_LAST_VISIBLE)).bind(t).fetch_one(&s.pool).await.unwrap();
        assert_eq!(topics::last_visible_activity(&s.pool, t).await.unwrap(), old_last, "last_visible_activity of topic {t}");
    }
    assert_eq!(topics::last_line(&s.pool, s.topics[0]).await.unwrap().as_deref(), Some("b-button"));
    assert_eq!(topics::last_line(&s.pool, s.topics[1]).await.unwrap().as_deref(), Some("c-last"));
    assert_eq!(topics::last_line(&s.pool, s.topics[2]).await.unwrap(), None);
    assert_eq!(topics::last_line(&s.pool, s.topics[3]).await.unwrap(), None);
    assert_eq!(topics::last_visible_activity(&s.pool, s.topics[0]).await.unwrap(), Some(800));
    assert_eq!(topics::last_visible_activity(&s.pool, s.topics[2]).await.unwrap(), None);
    assert_eq!(topics::thread_activity(&s.pool, s.topics[3]).await.unwrap().iter().map(|a| a.1).collect::<Vec<_>>(), [78]);
}
