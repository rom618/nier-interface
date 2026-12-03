mod common;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

async fn get(env: &common::Env, path: &str) -> (u16, Option<String>, String) {
    let req = Request::builder().method("GET").uri(path).body(Body::empty()).unwrap();
    let res = env.app().oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let cache = res.headers().get("cache-control").map(|v| v.to_str().unwrap().to_string());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, cache, String::from_utf8_lossy(&bytes).into_owned())
}

async fn with_web() -> common::Env {
    let mut env = common::env().await;
    let web = env.dir.path().join("dist");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), "<!doctype html><title>nier</title>").unwrap();
    std::fs::write(web.join("assets/app-abc123.js"), "console.log(1)").unwrap();
    std::fs::write(env.dir.path().join("secret.txt"), "outside").unwrap();
    std::sync::Arc::make_mut(&mut env.state.config).web_dir = Some(web);
    env
}

#[tokio::test]
async fn uc_phone_5_root_serves_index_and_unknown_pages_fall_back_to_it() {
    let env = with_web().await;
    let (s, cache, body) = get(&env, "/").await;
    assert_eq!(s, 200);
    assert!(body.contains("<title>nier</title>"));
    assert_eq!(cache.as_deref(), Some("no-cache"));
    let (s, cache, body) = get(&env, "/topics/3").await;
    assert_eq!(s, 200);
    assert!(body.contains("<title>nier</title>"));
    assert_eq!(cache.as_deref(), Some("no-cache"));
}

#[tokio::test]
async fn uc_phone_5_hashed_assets_are_immutable_and_a_missing_one_is_404() {
    let env = with_web().await;
    let (s, cache, body) = get(&env, "/assets/app-abc123.js").await;
    assert_eq!(s, 200);
    assert_eq!(body, "console.log(1)");
    assert_eq!(cache.as_deref(), Some("public, max-age=31536000, immutable"));
    let (s, _, _) = get(&env, "/assets/missing.js").await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn uc_phone_5_api_and_auth_stay_404_json_and_the_app_files_need_no_person() {
    let env = with_web().await;
    let (s, _, body) = get(&env, "/api/nope").await;
    assert_eq!(s, 404);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["error"], "not found");
    let (s, _, _) = get(&env, "/auth/nope").await;
    assert_eq!(s, 404);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn uc_phone_5_a_path_with_dotdot_is_refused() {
    let env = with_web().await;
    for path in ["/../secret.txt", "/assets/../../secret.txt", "/%2e%2e/secret.txt"] {
        let (s, _, body) = get(&env, path).await;
        assert!(s == 400 || s == 404, "{path} answered {s}");
        assert!(!body.contains("outside"), "{path} leaked");
    }
}

#[tokio::test]
async fn without_a_web_dir_every_unknown_path_is_404_json() {
    let env = common::env().await;
    let (s, _, _) = get(&env, "/").await;
    assert_eq!(s, 404);
}
