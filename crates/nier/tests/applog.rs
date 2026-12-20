mod common;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use nier::db::app_logs as q;
use nier::services::applog::{self, Outcome, Target};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;

fn subscriber(layer: applog::AppLogLayer) -> impl tracing::Subscriber + Send + Sync {
    tracing_subscriber::registry().with(layer.with_filter(applog::filter()))
}

async fn wait_for_rows(pool: &nier::db::Pool, n: i64) {
    for _ in 0..100 {
        if q::count(pool).await.unwrap() >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("expected {n} rows, got {}", q::count(pool).await.unwrap());
}

#[tokio::test]
async fn uc_applog_1_events_reach_the_table_through_the_writer() {
    let env = common::env().await;
    let (layer, feed) = applog::channel();
    let _guard = tracing::subscriber::set_default(subscriber(layer));
    applog::spawn_writer(env.state.pool.clone(), feed);
    tracing::info!(target: "applog", component = "workers", topic = 14, thread = 22, worker = 7, ms = 90, "worker ready");
    tracing::warn!(target: "applog", component = "workers", thread = 22, "worker start blocked");
    wait_for_rows(&env.state.pool, 2).await;
    let rows = q::after(&env.state.pool, 0, 10).await.unwrap();
    assert_eq!(rows[0].level, "info");
    assert_eq!(rows[0].component, "workers");
    assert_eq!(rows[0].msg, "worker ready");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&rows[0].ids).unwrap()["thread"], "22");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&rows[0].fields).unwrap()["ms"], 90);
    assert_eq!(rows[1].level, "warn");
}

#[tokio::test]
async fn uc_applog_3_a_full_queue_drops_lines_and_the_next_batch_says_so() {
    let env = common::env().await;
    let (layer, feed) = applog::channel_sized(2);
    let _guard = tracing::subscriber::set_default(subscriber(layer));
    for i in 0..10 {
        tracing::info!(target: "applog", component = "t", n = i, "x");
    }
    assert_eq!(feed.dropped(), 8);
    applog::spawn_writer(env.state.pool.clone(), feed);
    wait_for_rows(&env.state.pool, 3).await;
    let rows = q::after(&env.state.pool, 0, 10).await.unwrap();
    assert_eq!(rows[0].msg, "lines dropped");
    assert_eq!(rows[0].level, "warn");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&rows[0].fields).unwrap()["n"], 8);
}

#[tokio::test]
async fn uc_applog_4_retention_deletes_old_rows_in_chunks_and_counts_unshipped_losses() {
    let env = common::env_with(|c| c.log_days = 14).await;
    let (layer, mut feed) = applog::channel();
    let _guard = tracing::subscriber::set_default(subscriber(layer));
    let now = nier::db::now_ms();
    let day = 24 * 3600 * 1000;
    let rows: Vec<q::Row> = (0..12_000)
        .map(|i| q::Row { id: 0, at: if i < 11_000 { now - 20 * day } else { now - day }, level: "info".into(), component: "t".into(), ids: "{}".into(), msg: "m".into(), fields: "{}".into() })
        .collect();
    q::insert_batch(&env.state.pool, &rows).await.unwrap();
    q::set_shipped(&env.state.pool, 5_000).await.unwrap();
    let removed = applog::prune(&env.state, now).await.unwrap();
    assert_eq!(removed, 11_000);
    assert_eq!(q::count(&env.state.pool).await.unwrap(), 1_000);
    let lines = feed.drain();
    let lost = lines.iter().find(|l| l.msg == "unshipped lines lost").expect("loss line");
    assert_eq!(lost.fields["n"], 6_000);
    assert_eq!(lost.level, "warn");
}

#[derive(Clone, Default)]
struct Fake {
    seen: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
    status: Arc<Mutex<u16>>,
    hang: bool,
}

async fn fake_logs(State(f): State<Fake>, headers: HeaderMap, body: axum::Json<serde_json::Value>) -> impl IntoResponse {
    if f.hang {
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
    let key = headers.get("x-ciel-key").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    f.seen.lock().unwrap().push((key, body.0.clone()));
    let status = *f.status.lock().unwrap();
    let n = body.0["lines"].as_array().map(|a| a.len()).unwrap_or(0);
    let mut h = HeaderMap::new();
    if status == 429 {
        h.insert("retry-after", "60".parse().unwrap());
    }
    (StatusCode::from_u16(status).unwrap(), h, axum::Json(serde_json::json!({"accepted": n, "truncated": 0, "spooled": "logs-1"})))
}

async fn fake_agent(fake: Fake) -> String {
    let app = Router::new().route("/api/v1/logs", post(fake_logs)).with_state(fake);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}/api/v1/logs")
}

fn rows(n: usize) -> Vec<q::Row> {
    (0..n).map(|i| q::Row { id: 0, at: 1_000 + i as i64, level: "info".into(), component: "workers".into(), ids: "{\"thread\":\"22\"}".into(), msg: "worker ready".into(), fields: "{\"ms\":1}".into() }).collect()
}

#[tokio::test]
async fn uc_applog_2_the_shipper_posts_batches_with_the_key_and_moves_the_cursor() {
    let env = common::env().await;
    q::insert_batch(&env.state.pool, &rows(7)).await.unwrap();
    let fake = Fake { status: Arc::new(Mutex::new(200)), ..Default::default() };
    let url = fake_agent(fake.clone()).await;
    let target = Target { url, key: "k-test-key".into(), timeout: Duration::from_secs(3) };
    let client = reqwest::Client::new();
    let out = applog::ship_once(&env.state.pool, &client, &target, 5).await;
    assert_eq!(out, Outcome::Sent { rows: 5, full: true });
    let out = applog::ship_once(&env.state.pool, &client, &target, 5).await;
    assert_eq!(out, Outcome::Sent { rows: 2, full: false });
    assert_eq!(applog::ship_once(&env.state.pool, &client, &target, 5).await, Outcome::Idle);
    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].0, "k-test-key");
    let (stream, upto) = q::state(&env.state.pool).await.unwrap();
    assert_eq!(upto, 7);
    assert_eq!(seen[0].1["app"], "nier");
    assert_eq!(seen[0].1["stream"], stream.as_str());
    let l = &seen[0].1["lines"][0];
    assert_eq!(l["seq"], 1);
    assert_eq!(l["component"], "workers");
    assert_eq!(l["ids"]["thread"], "22");
    assert_eq!(seen[1].1["lines"][1]["seq"], 7);
}

#[tokio::test]
async fn uc_applog_2_agent_answers_decide_the_cursor_and_the_wait() {
    let env = common::env().await;
    q::insert_batch(&env.state.pool, &rows(3)).await.unwrap();
    let fake = Fake { status: Arc::new(Mutex::new(429)), ..Default::default() };
    let url = fake_agent(fake.clone()).await;
    let target = Target { url, key: "k".into(), timeout: Duration::from_secs(3) };
    let client = reqwest::Client::new();
    for (status, outcome) in [(429, Outcome::RateLimited(Duration::from_secs(60))), (404, Outcome::OldAgent), (413, Outcome::TooLarge), (500, Outcome::Failed), (401, Outcome::Failed)] {
        *fake.status.lock().unwrap() = status;
        assert_eq!(applog::ship_once(&env.state.pool, &client, &target, 500).await, outcome, "status {status}");
        assert_eq!(q::state(&env.state.pool).await.unwrap().1, 0, "cursor after {status}");
    }
    *fake.status.lock().unwrap() = 400;
    assert_eq!(applog::ship_once(&env.state.pool, &client, &target, 500).await, Outcome::Rejected);
    assert_eq!(q::state(&env.state.pool).await.unwrap().1, 3);
}

#[tokio::test]
async fn uc_applog_2_an_unreachable_agent_keeps_the_rows() {
    let env = common::env().await;
    q::insert_batch(&env.state.pool, &rows(2)).await.unwrap();
    let target = Target { url: "http://127.0.0.1:1/api/v1/logs".into(), key: "k".into(), timeout: Duration::from_millis(300) };
    assert_eq!(applog::ship_once(&env.state.pool, &reqwest::Client::new(), &target, 500).await, Outcome::Failed);
    assert_eq!(q::state(&env.state.pool).await.unwrap().1, 0);
}

#[tokio::test]
async fn uc_applog_2_a_hanging_agent_never_slows_a_request_or_the_emitters() {
    let env = common::env().await;
    q::insert_batch(&env.state.pool, &rows(3)).await.unwrap();
    let url = fake_agent(Fake { status: Arc::new(Mutex::new(200)), hang: true, ..Default::default() }).await;
    let target = Target { url, key: "k".into(), timeout: Duration::from_millis(300) };
    let pool = env.state.pool.clone();
    let shipping = tokio::spawn(async move { applog::ship_once(&pool, &reqwest::Client::new(), &target, 500).await });
    let (layer, feed) = applog::channel_sized(8);
    let _guard = tracing::subscriber::set_default(subscriber(layer));
    let started = std::time::Instant::now();
    for _ in 0..5_000 {
        tracing::info!(target: "applog", component = "t", "x");
    }
    let (status, _) = env.call("GET", "/api/health", None).await;
    assert!(started.elapsed() < Duration::from_millis(250), "emitting and a request took {:?}", started.elapsed());
    assert_eq!(status, StatusCode::OK);
    assert_eq!(feed.dropped(), 4_992);
    assert_eq!(shipping.await.unwrap(), Outcome::Failed);
}

#[tokio::test]
async fn no_dsn_or_switched_off_means_local_only() {
    let env = common::env_with(|c| c.ciel_logs = Some("http://127.0.0.1:1".into())).await;
    assert!(applog::load_target(&env.state.config).is_none());
    std::fs::write(&env.state.config.dsn_path, "http://abc123@127.0.0.1:8743/23\n").unwrap();
    let t = applog::load_target(&env.state.config).unwrap();
    assert_eq!(t.url, "http://127.0.0.1:1/api/v1/logs");
    assert_eq!(t.key, "abc123");
    let off = common::env_with(|c| c.ciel_logs = None).await;
    std::fs::write(&off.state.config.dsn_path, "http://abc123@127.0.0.1:8743/23\n").unwrap();
    assert!(applog::load_target(&off.state.config).is_none());
    assert_eq!(nier::config::ciel_logs_url(None).as_deref(), Some("http://127.0.0.1:8743"));
    assert_eq!(nier::config::ciel_logs_url(Some("off".into())), None);
}
