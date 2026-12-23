use axum::Router;
use axum::extract::ConnectInfo;
use axum::routing::get;
use nier::http::boot::{Gate, Ready, gate, serve};
use nier::services::boot_status::BootStatus;
use nier::services::peer::Peer;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn get_json(addr: &str, path: &str) -> (u16, String, serde_json::Value) {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET {path} HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    let status = out.split(' ').nth(1).unwrap().parse().unwrap();
    let body = out.split_once("\r\n\r\n").unwrap().1.to_string();
    let json = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    (status, body, json)
}

#[tokio::test]
async fn the_gate_answers_503_then_hands_over() {
    let boot = Arc::new(BootStatus::default());
    let g = Gate::new(boot);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = gate(g.clone()).into_make_service_with_connect_info::<Peer>();
    let server = tokio::spawn(async move { axum::serve(listener, app).await });

    let (status, _, body) = get_json(&addr, "/api/health").await;
    assert_eq!(status, 503);
    assert_eq!(body["ok"], false);
    assert_eq!(body["phase"], "migrating");
    assert_eq!(body["pid"], std::process::id());
    assert_eq!(body["build"], nier::BUILD_ID);

    let (status, _, body) = get_json(&addr, "/api/x").await;
    assert_eq!(status, 503);
    assert!(body["error"].is_string());

    g.open(Router::new().route("/api/x", get(|| async { "full" })).route("/api/peer", get(|ConnectInfo(_): ConnectInfo<Peer>| async { "seen" })));
    let (status, text, _) = get_json(&addr, "/api/x").await;
    assert_eq!((status, text.as_str()), (200, "full"));
    let (status, text, _) = get_json(&addr, "/api/peer").await;
    assert_eq!((status, text.as_str()), (200, "seen"));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn during_a_slow_migration_health_says_migrating_and_routes_503() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slow.db");
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path).create_if_missing(true).foreign_keys(true).journal_mode(sqlx::sqlite::SqliteJournalMode::Wal);
    let setup = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(options.clone()).await.unwrap();
    let full = sqlx::migrate!("./migrations");
    let last = full.iter().map(|m| m.version).max().unwrap();
    let old = sqlx::migrate::Migrator { migrations: std::borrow::Cow::Owned(full.iter().filter(|m| m.version < last).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&setup).await.unwrap();
    setup.close().await;

    let blocker = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
    let held = Arc::new(std::sync::Mutex::new(None));
    let (holding, runtime) = (held.clone(), tokio::runtime::Handle::current());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let boot = Arc::new(BootStatus::default());
    let reporting = boot.clone();
    let server = tokio::spawn(serve(listener, None, boot, async move {
        let report = |stage: nier::db::Stage| {
            if matches!(stage, nier::db::Stage::Migrate { .. }) {
                let mut tx = tokio::task::block_in_place(|| runtime.block_on(nier::db::begin_write(&blocker))).unwrap();
                tokio::task::block_in_place(|| runtime.block_on(sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('alpha', 'task', 'active', '/t/1', 1, 2)").execute(&mut *tx))).unwrap();
                *holding.lock().unwrap() = Some(tx);
            }
            reporting.report(stage);
        };
        let pool = nier::db::connect_reporting(&path, &report).await?;
        reporting.startup();
        pool.close().await;
        Ok(Ready { main: Router::new().route("/api/health", get(|| async { "full" })), extra: Router::new() })
    }));

    let mut seen = None;
    for _ in 0..100 {
        let (status, _, body) = get_json(&addr, "/api/health").await;
        assert_eq!(status, 503);
        if body["step"] == "migrate" {
            seen = Some(body);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let body = seen.expect("health never reported the migrate step");
    assert_eq!(body["phase"], "migrating");
    assert_eq!(body["pending"], serde_json::json!([last]));
    assert_eq!(get_json(&addr, "/api/topics").await.0, 503);
    assert_eq!(get_json(&addr, "/").await.0, 503);

    let tx = held.lock().unwrap().take().unwrap();
    tx.commit().await.unwrap();
    let mut served = false;
    for _ in 0..400 {
        let (status, text, _) = get_json(&addr, "/api/health").await;
        if status == 200 {
            assert_eq!(text, "full");
            served = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(served, "the full router never took over");
    server.abort();
}
