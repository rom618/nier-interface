mod common;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use nier::db::Swap;
use nier::engine::fake::FakeEngine;
use nier::services::bugs::MemorySink;
use nier::services::mirror_watch::{self, Watch};
use nier::{AppState, config::Config, db};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use tower::ServiceExt;
use utoipa::OpenApi;

struct Mirror {
    dir: tempfile::TempDir,
    state: AppState,
    swap: Swap,
    engine: Arc<FakeEngine>,
}

async fn vacuum(env: &common::Env, dest: &Path) {
    let _ = std::fs::remove_file(dest);
    sqlx::query("VACUUM INTO ?").bind(dest.to_str().unwrap()).execute(&env.state.pool).await.unwrap();
}

async fn mirror_of(env: &common::Env) -> Mirror {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::for_dir(dir.path());
    config.mirror = true;
    vacuum(env, &config.db_path).await;
    let swap = Swap::default();
    let pool = db::connect_mirror(&config.db_path, &swap).await.unwrap();
    let engine = Arc::new(FakeEngine::new());
    let mut state = AppState::new(pool, Arc::new(config), engine.clone(), Arc::new(MemorySink::default()));
    state.client_token = Arc::new(common::CLIENT_TOKEN.to_string());
    Mirror { dir, state, swap, engine }
}

impl Mirror {
    async fn call(&self, method: &str, path: &str, body: Option<serde_json::Value>) -> (u16, serde_json::Value) {
        let mut req = Request::builder().method(method).uri(path).header("x-nier-client", common::CLIENT_TOKEN);
        let body = match body {
            Some(v) => {
                req = req.header("content-type", "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let res = nier::router(self.state.clone()).oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status().as_u16();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
    }
}

async fn seeded() -> (common::Env, i64, i64) {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    let topic = nier::db::topics::get_topic_by_name(&env.state.pool, "job").await.unwrap().unwrap();
    let dir = env.topic_folder("job").await;
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::write(dir.join("out/note.txt"), "hello").unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "first"}))).await;
    env.settle(thread).await;
    (env, topic.id, thread)
}

#[tokio::test]
async fn uc_phone_8_a_mirror_answers_reads_refuses_writes_and_starts_no_worker() {
    let (env, topic, thread) = seeded().await;
    let m = mirror_of(&env).await;
    Watch::start(&m.state);
    let (s, v) = m.call("GET", "/api/topics", None).await;
    assert_eq!(s, 200);
    assert_eq!(v[0]["name"], "job");
    let (s, v) = m.call("GET", &format!("/api/threads/{thread}/events?limit=20"), None).await;
    assert_eq!(s, 200);
    assert!(v.as_array().unwrap().iter().any(|e| e["body"]["text"] == "first"));
    let (s, v) = m.call("GET", "/api/me", None).await;
    assert_eq!(s, 200);
    assert_eq!((v["read_only"].clone(), v["mirror"].clone()), (json!(true), json!(true)));
    assert!(v["as_of"].as_i64().unwrap() > 0);
    let (s, v) = m.call("GET", "/api/health", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["mirror"], true);
    assert_eq!(v["as_of"], json!(m.state.snapshot.as_of()));
    let (s, _) = m.call("POST", "/api/topics", Some(json!({"name": "x", "kind": "task"}))).await;
    assert_eq!(s, 403);
    let (s, _) = m.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "no"}))).await;
    assert_eq!(s, 403);
    let (s, _) = m.call("GET", "/api/agent/topics", None).await;
    assert_eq!(s, 404);
    assert_eq!(m.state.workers.len(), 0);
    assert!(m.engine.sent("nier-1").is_empty());
    let _ = (topic, &m.dir);
}

#[tokio::test]
async fn uc_phone_8_files_come_from_the_mirror_topics_folder_not_the_stored_path() {
    let (env, topic, _) = seeded().await;
    let m = mirror_of(&env).await;
    let folder = m.state.config.topics_dir.join(topic.to_string());
    std::fs::create_dir_all(folder.join("out")).unwrap();
    std::fs::write(folder.join("out/copy.txt"), "mirrored").unwrap();
    let (s, v) = m.call("GET", &format!("/api/topics/{topic}/folder?dir=out"), None).await;
    assert_eq!(s, 200);
    assert_eq!(v[0]["path"], "out/copy.txt");
}

#[tokio::test]
async fn uc_phone_8_no_read_route_writes_to_the_snapshot() {
    let (env, topic, thread) = seeded().await;
    let m = mirror_of(&env).await;
    let skip = ["/api/stats", "/api/usage", "/api/accounts/threads", "/api/stream", "/api/reader", "/api/agent"];
    let mut checked = 0;
    for (path, item) in &nier::ApiDoc::openapi().paths.paths {
        if item.get.is_none() || skip.iter().any(|p| path.starts_with(p)) || path == "/auth/ciel" {
            continue;
        }
        let url = path.replace("{id}", &thread.to_string()).replace("{n}", "0").replace("{rule_id}", "1").replace("{repo}", "nier").replace("{event_id}", "1").replace("{held_id}", "1");
        let url = if path.starts_with("/api/topics/") { path.replace("{id}", &topic.to_string()) } else { url };
        let url = format!("{url}{}", if url.contains("raw") { "?path=out/none" } else { "" });
        let (s, body) = m.call("GET", &url, None).await;
        assert!(s != 500, "GET {path} answered 500: {body}");
        checked += 1;
    }
    assert!(checked > 15, "checked only {checked}");
}

#[tokio::test]
async fn uc_phone_9_replacing_the_file_is_picked_up_and_as_of_moves() {
    let (env, _, _) = seeded().await;
    let mut m = mirror_of(&env).await;
    let (_, before) = m.call("GET", "/api/topics", None).await;
    assert_eq!(before.as_array().unwrap().len(), 1);
    let mut watch = Watch::start(&m.state);
    let first = m.state.snapshot.as_of();
    assert!(first > 0);
    assert!(!watch.poll(&m.state, &m.swap));
    let mut rx = m.state.bus.subscribe();

    env.new_thread("second").await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let next = m.dir.path().join("nier.db.next");
    vacuum(&env, &next).await;
    std::fs::rename(&next, &m.state.config.db_path).unwrap();

    assert!(watch.poll(&m.state, &m.swap));
    assert!(m.state.snapshot.as_of() > first);
    let msg = rx.try_recv().unwrap();
    assert_eq!(msg.name(), "snapshot");
    let (_, after) = m.call("GET", "/api/topics", None).await;
    assert_eq!(after.as_array().unwrap().len(), 2);
    let (_, me) = m.call("GET", "/api/me", None).await;
    assert_eq!(me["as_of"], json!(m.state.snapshot.as_of()));
    m.engine = Arc::new(FakeEngine::new());
}

#[tokio::test]
async fn a_snapshot_from_a_newer_binary_is_refused() {
    let env = common::env().await;
    sqlx::query("INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (999999, 'future', 1, x'00', 0)").execute(&env.state.pool).await.unwrap();
    let m = mirror_of(&env).await;
    let err = mirror_watch::ensure_known(&m.state.pool).await.unwrap_err();
    assert!(err.contains("999999"), "{err}");
    let ok = common::env().await;
    let m = mirror_of(&ok).await;
    assert!(mirror_watch::ensure_known(&m.state.pool).await.is_ok());
}

#[tokio::test]
async fn uc_phone_11_a_mirror_without_a_snapshot_answers_health_not_ok_and_serves_once_the_file_appears() {
    let env = seeded().await.0;
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::for_dir(dir.path());
    config.mirror = true;
    let swap = Swap::default();
    let pool = db::connect_mirror(&config.db_path, &swap).await.unwrap();
    let mut state = AppState::new(pool, Arc::new(config), Arc::new(FakeEngine::new()), Arc::new(MemorySink::default()));
    state.client_token = Arc::new(common::CLIENT_TOKEN.to_string());
    let m = Mirror { dir, state, swap, engine: Arc::new(FakeEngine::new()) };

    let (s, v) = m.call("GET", "/api/health", None).await;
    assert_eq!(s, 200);
    assert_eq!((v["ok"].clone(), v["mirror"].clone(), v["as_of"].clone()), (json!(false), json!(true), json!(0)));

    let waiter = {
        let (state, swap) = (m.state.clone(), m.swap.clone());
        tokio::spawn(async move { mirror_watch::wait_for_db(&state, &swap, std::time::Duration::from_millis(20)).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!waiter.is_finished());
    vacuum(&env, &m.state.config.db_path).await;
    let waited = waiter.await.unwrap();
    assert!(waited.is_ok(), "{waited:?}");

    let (s, v) = m.call("GET", "/api/health", None).await;
    assert_eq!((s, v["ok"].clone()), (200, json!(true)));
    let (s, v) = m.call("GET", "/api/topics", None).await;
    assert_eq!(s, 200);
    assert_eq!(v[0]["name"], "job");
}
