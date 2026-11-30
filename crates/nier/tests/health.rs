use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use nier::{AppState, config::Config, db};
use std::sync::Arc;
use tower::ServiceExt;

#[tokio::test]
async fn health_reports_db() {
    let dir = tempfile::tempdir().unwrap();
    let config = Arc::new(Config::for_dir(dir.path()));
    let pool = db::connect(&config.db_path).await.unwrap();
    let app = nier::router(AppState::new(pool, config));
    let res = app.oneshot(Request::get("/api/health").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.status(), 200);
    let body: serde_json::Value = serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["db"], true);
}

#[tokio::test]
async fn fts5_is_available() {
    let dir = tempfile::tempdir().unwrap();
    let pool = db::connect(&dir.path().join("t.db")).await.unwrap();
    sqlx::query("INSERT INTO events_fts(text, thread_id, topic_id) VALUES ('hello world', 1, 1)").execute(&pool).await.unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events_fts WHERE events_fts MATCH 'hello'").fetch_one(&pool).await.unwrap();
    assert_eq!(n, 1);
}
