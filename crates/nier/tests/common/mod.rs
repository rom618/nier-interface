#![allow(dead_code)]
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use nier::{AppState, config::Config, db};
use std::sync::Arc;
use tower::ServiceExt;

pub struct Env {
    pub dir: tempfile::TempDir,
    pub state: AppState,
}

pub async fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let config = Arc::new(Config::for_dir(dir.path()));
    std::fs::create_dir_all(&config.issues_dir).unwrap();
    let pool = db::connect(&config.db_path).await.unwrap();
    Env { state: AppState::new(pool, config), dir }
}

impl Env {
    pub fn app(&self) -> Router {
        nier::router(self.state.clone())
    }

    pub async fn call(&self, method: &str, path: &str, body: Option<serde_json::Value>) -> (StatusCode, serde_json::Value) {
        let mut req = Request::builder().method(method).uri(path);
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
}
