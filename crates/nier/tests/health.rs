mod common;
use nier::db;

#[tokio::test]
async fn health_reports_db_and_workers() {
    let env = common::env().await;
    let (s, body) = env.call("GET", "/api/health", None).await;
    assert_eq!(s, 200);
    assert_eq!(body["ok"], true);
    assert_eq!(body["phase"], "ready");
    assert_eq!(body["pid"], std::process::id());
    assert_eq!(body["db"], true);
    assert_eq!(body["workers"], 0);
    assert_eq!(body["delivering"], 0);
    assert_eq!(body["build"], nier::BUILD_ID);
    assert_eq!(body["api"], nier::API_VERSION);
}

#[tokio::test]
async fn fts5_is_available() {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::connect(&dir.path().join("t.db")).await.unwrap();
    sqlx::query("INSERT INTO events_fts(text, thread_id, topic_id) VALUES ('hello world', 1, 1)").execute(&pool).await.unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events_fts WHERE events_fts MATCH 'hello'").fetch_one(&pool).await.unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn health_fails_with_503_when_disk_full() {
    let env = common::env().await;
    env.disk.set_free(0);
    nier::services::disk::check_once(&env.state).await;
    let (s, body) = env.call("GET", "/api/health", None).await;
    assert_eq!(s, 503);
    assert_eq!(body["ok"], false);
    assert_eq!(body["disk_full"], true);
    assert_eq!(body["disk_free"], 0);
    env.disk.set_free(10 << 30);
    for _ in 0..nier::services::disk::RECOVER_PROBES {
        nier::services::disk::check_once(&env.state).await;
    }
    let (s, body) = env.call("GET", "/api/health", None).await;
    assert_eq!(s, 200);
    assert_eq!(body["ok"], true);
    assert_eq!(body["disk_full"], false);
}
