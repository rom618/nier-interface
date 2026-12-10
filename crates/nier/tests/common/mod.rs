#![allow(dead_code)]
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use nier::engine::fake::FakeEngine;
use nier::services::bugs::MemorySink;
use nier::{AppState, config::Config, db};
use std::sync::Arc;
use tower::ServiceExt;

pub const CLIENT_TOKEN: &str = "test-client-token-0123456789abcdef0123456789abcdef";

pub struct Env {
    pub dir: tempfile::TempDir,
    pub state: AppState,
    pub engine: Arc<FakeEngine>,
    pub sink: Arc<MemorySink>,
}

pub async fn env() -> Env {
    env_with(|_| {}).await
}

pub async fn env_with(tune: impl FnOnce(&mut Config)) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::for_dir(dir.path());
    tune(&mut config);
    let config = Arc::new(config);
    std::fs::create_dir_all(&config.topics_dir).unwrap();
    let pool = db::connect(&config.db_path).await.unwrap();
    let engine = Arc::new(FakeEngine::new());
    let sink = Arc::new(MemorySink::default());
    let mut state = AppState::new(pool, config, engine.clone(), sink.clone());
    state.client_token = Arc::new(CLIENT_TOKEN.to_string());
    Env { state, dir, engine, sink }
}

impl Env {
    pub fn app(&self) -> Router {
        nier::router(self.state.clone())
    }

    pub async fn call(&self, method: &str, path: &str, body: Option<serde_json::Value>) -> (StatusCode, serde_json::Value) {
        self.call_with(method, path, body, &[("x-nier-client", CLIENT_TOKEN)]).await
    }

    pub async fn call_with(&self, method: &str, path: &str, body: Option<serde_json::Value>, headers: &[(&str, &str)]) -> (StatusCode, serde_json::Value) {
        let mut req = Request::builder().method(method).uri(path);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let body = match body {
            Some(v) => {
                req = req.header("content-type", "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let res = self.app().oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
    }

    pub async fn topic_folder(&self, name: &str) -> std::path::PathBuf {
        let topic = nier::db::topics::get_topic_by_name(&self.state.pool, name).await.unwrap().unwrap();
        std::path::PathBuf::from(topic.folder)
    }

    pub async fn app_get(&self, path: &str, authorization: &str) -> (u16, String) {
        let req = Request::builder().method("GET").uri(path).header("authorization", authorization).body(Body::empty()).unwrap();
        let res = self.app().oneshot(req).await.unwrap();
        let status = res.status().as_u16();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn new_thread(&self, name: &str) -> i64 {
        let (_, t) = self.call("POST", "/api/topics", Some(serde_json::json!({"name": name, "kind": "task"}))).await;
        t["threads"][0]["id"].as_i64().unwrap()
    }

    pub async fn events(&self, thread: i64) -> Vec<serde_json::Value> {
        let (_, page) = self.call("GET", &format!("/api/threads/{thread}/events?limit=200"), None).await;
        page.as_array().unwrap().clone()
    }

    pub async fn wait_sent(&self, name: &str, n: usize) -> Vec<String> {
        for _ in 0..400 {
            let sent = self.engine.sent(name);
            if sent.len() >= n {
                return sent;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("{name} never got {n} pastes: {:?}", self.engine.sent(name));
    }

    pub async fn settle(&self, thread: i64) {
        for _ in 0..400 {
            let queued = self.events(thread).await.iter().any(|e| e["kind"] == "user_text" && e["body"]["delivery"] == "queued");
            if !queued {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("messages of thread {thread} stayed queued");
    }

    pub async fn idle(&self, thread: i64) {
        for _ in 0..400 {
            let busy = self.state.lanes.busy(thread)
                // a pi or codex worker reads as idle between its bootstrap reply and the echo of the first message
                || !nier::db::events::delivered_unechoed(&self.state.pool, thread, i64::MAX).await.unwrap().is_empty()
                || match self.state.workers.get(thread) {
                    Some(r) => nier::services::workers::turn_active(&r) || nier::services::workers::busy(&self.state, &r).await,
                    None => false,
                };
            if !busy {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the worker of thread {thread} never went idle");
    }

    pub async fn wait_delivery(&self, thread: i64, event_id: i64, state: &str) -> serde_json::Value {
        for _ in 0..400 {
            if let Some(e) = self.events(thread).await.into_iter().find(|e| e["id"] == event_id) {
                if e["body"]["delivery"] == state {
                    return e;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("event {event_id} never reached delivery {state}: {:?}", self.events(thread).await);
    }

    pub async fn wait_events(&self, thread: i64, n: usize) -> Vec<serde_json::Value> {
        for _ in 0..200 {
            let e = self.events(thread).await;
            if e.len() >= n {
                return e;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("expected {n} events, have {:?}", self.events(thread).await);
    }
}
