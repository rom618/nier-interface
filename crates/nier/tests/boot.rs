use axum::Router;
use axum::extract::ConnectInfo;
use axum::routing::get;
use nier::http::boot::{Gate, gate};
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
