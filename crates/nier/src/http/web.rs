use crate::AppState;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::Json;
use std::path::Path;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

pub const IMMUTABLE: &str = "public, max-age=31536000, immutable";
pub const NO_CACHE: &str = "no-cache";

fn is_api(path: &str) -> bool {
    path == "/api" || path == "/auth" || path.starts_with("/api/") || path.starts_with("/auth/")
}

fn climbs(path: &str) -> bool {
    let lower = path.to_ascii_lowercase().replace("%2e", ".").replace("%2f", "/").replace("%5c", "\\");
    lower.split(['/', '\\']).any(|seg| seg == "..")
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "not found"}))).into_response()
}

fn rebuild(req: &Request) -> Request {
    let mut out = Request::builder().method(req.method().clone()).uri(req.uri().clone()).body(Body::empty()).expect("request");
    *out.headers_mut() = req.headers().clone();
    out
}

fn with_cache(mut res: Response, path: &str) -> Response {
    if !res.status().is_success() {
        return res;
    }
    let html = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/html"));
    let value = if path.starts_with("/assets/") {
        IMMUTABLE
    } else if html {
        NO_CACHE
    } else {
        return res;
    };
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    res
}

pub async fn serve(dir: Option<&Path>, req: Request) -> Response {
    let path = req.uri().path().to_string();
    let Some(dir) = dir else { return not_found() };
    if is_api(&path) {
        return not_found();
    }
    if climbs(&path) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error": "bad path"}))).into_response();
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return (StatusCode::METHOD_NOT_ALLOWED, Json(serde_json::json!({"error": "method not allowed"}))).into_response();
    }
    let files = ServeDir::new(dir).append_index_html_on_directories(true);
    let Ok(res) = files.oneshot(rebuild(&req)).await;
    if res.status() != StatusCode::NOT_FOUND {
        return with_cache(res.map(Body::new), &path);
    }
    if path.starts_with("/assets/") || path.rsplit('/').next().is_some_and(|name| name.contains('.')) {
        return not_found();
    }
    let Ok(index) = ServeFile::new(dir.join("index.html")).oneshot(rebuild(&req)).await;
    with_cache(index.map(Body::new), "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_and_auth_paths_are_not_pages() {
        assert!(is_api("/api/nope"));
        assert!(is_api("/auth/ciel"));
        assert!(!is_api("/apiary"));
        assert!(!is_api("/topics/3"));
    }

    #[test]
    fn climbing_paths_are_found_in_plain_and_encoded_form() {
        assert!(climbs("/../etc/passwd"));
        assert!(climbs("/a/%2e%2E/b"));
        assert!(climbs("/a/..%2fb"));
        assert!(!climbs("/a/b..c/d"));
        assert!(!climbs("/assets/index-abc.js"));
    }
}

pub async fn fallback(State(state): State<AppState>, req: Request) -> Response {
    serve(state.config.web_dir.as_deref(), req).await
}
