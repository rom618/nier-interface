use nier::db::events::{FAIL_HELD_QUEUED_SQL, FAIL_QUEUED_SQL};

#[tokio::test]
async fn failing_stale_queued_messages_uses_the_partial_index_instead_of_scanning_events() {
    let dir = tempfile::tempdir().unwrap();
    let pool = nier::db::connect(&dir.path().join("nier.db")).await.unwrap();
    for sql in [FAIL_HELD_QUEUED_SQL, FAIL_QUEUED_SQL] {
        let rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}"))).bind("e").fetch_all(&pool).await.unwrap();
        let plan = rows.into_iter().map(|r| r.3).collect::<Vec<_>>().join("\n");
        assert!(plan.contains("USING INDEX events_queued"), "{plan}");
    }
}
