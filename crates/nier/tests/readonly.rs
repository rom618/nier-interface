mod common;
use serde_json::json;
use utoipa::OpenApi;

const GATE: &str = "gate-secret-0123456789abcdef";

async fn gated() -> common::Env {
    common::env_with(|c| c.gate_secret = Some(GATE.into())).await
}

fn gate() -> [(&'static str, &'static str); 1] {
    [("x-nier-gate", GATE)]
}

fn spec_routes(write: bool) -> Vec<(String, String)> {
    let doc = nier::ApiDoc::openapi();
    let mut out = Vec::new();
    for (path, item) in &doc.paths.paths {
        let methods = [("GET", item.get.is_some()), ("POST", item.post.is_some()), ("PUT", item.put.is_some()), ("PATCH", item.patch.is_some()), ("DELETE", item.delete.is_some())];
        for (method, present) in methods {
            if present && (method != "GET") == write {
                out.push((method.to_string(), path.clone()));
            }
        }
    }
    out
}

fn concrete(path: &str) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let j = rest[i..].find('}').unwrap() + i;
        out.push('1');
        rest = &rest[j + 1..];
    }
    out.push_str(rest);
    out
}

#[tokio::test]
async fn uc_phone_1_a_gate_request_reads() {
    let env = gated().await;
    let t = env.new_thread("job").await;
    let topic_id = nier::db::topics::get_topic_by_name(&env.state.pool, "job").await.unwrap().unwrap().id;
    let dir = env.topic_folder("job").await;
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::write(dir.join("out/note.txt"), "hello").unwrap();
    for path in [
        "/api/topics".to_string(),
        format!("/api/threads/{t}/events?limit=20"),
        "/api/items".to_string(),
        "/api/slots".to_string(),
        "/api/pending".to_string(),
        "/api/stats".to_string(),
        format!("/api/topics/{topic_id}/folder?dir=out"),
        format!("/api/topics/{topic_id}/folder/raw?path=out/note.txt"),
    ] {
        let (s, _) = env.call_with("GET", &path, None, &gate()).await;
        assert!(s != 401 && s != 403, "{path} answered {s}");
    }
    let (s, _) = env.call_with("GET", &format!("/api/topics/{topic_id}/folder/raw?path=out/note.txt"), None, &gate()).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn uc_phone_2_every_write_route_is_refused_for_a_gate_request() {
    let env = gated().await;
    let writes = spec_routes(true);
    assert!(writes.len() > 40, "spec yielded {} write routes", writes.len());
    for (method, path) in writes {
        if path.starts_with("/api/agent") || path.starts_with("/auth") || nier::services::previews::is_mint_path(&concrete(&path)) {
            continue;
        }
        let url = concrete(&path);
        let (s, body) = env.call_with(&method, &url, Some(json!({})), &gate()).await;
        assert_eq!(s, 403, "{method} {path}");
        assert_eq!(body["error"], "read-only", "{method} {path}");
    }
}

#[tokio::test]
async fn uc_phone_2_a_gate_request_may_mint_an_html_preview_it_only_reads() {
    let env = gated().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    std::fs::write(env.topic_folder("job").await.join("out/page.html"), "<h1>hi</h1>").unwrap();
    let (s, v) = env.call_with("POST", &format!("/api/topics/{id}/folder/preview"), Some(json!({"path": "out/page.html"})), &gate()).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["url"].as_str().unwrap().starts_with("/preview/"));
}

#[tokio::test]
async fn uc_phone_2_agent_routes_never_accept_the_gate() {
    let env = gated().await;
    for (method, path) in spec_routes(true) {
        if !path.starts_with("/api/agent") {
            continue;
        }
        let (s, _) = env.call_with(&method, &concrete(&path), Some(json!({})), &gate()).await;
        assert_eq!(s, 401, "{method} {path}");
    }
}

#[tokio::test]
async fn uc_phone_3_a_wrong_or_missing_gate_secret_is_unauthorized() {
    let env = gated().await;
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("x-nier-gate", "wrong")]).await;
    assert_eq!(s, 401);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[]).await;
    assert_eq!(s, 401);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("x-nier-gate", "")]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn uc_phone_3_without_a_configured_secret_the_gate_header_is_ignored() {
    let env = common::env().await;
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("x-nier-gate", GATE)]).await;
    assert_eq!(s, 401);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("x-nier-gate", "")]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn uc_phone_4_the_desktop_token_still_writes() {
    let env = gated().await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    assert_eq!(s, 200, "{t}");
    let (s, _) = env.call_with("POST", "/api/topics", Some(json!({"name": "other", "kind": "task"})), &gate()).await;
    assert_eq!(s, 403);
}

#[tokio::test]
async fn uc_phone_4_me_tells_each_person_what_it_is() {
    let env = gated().await;
    let (s, v) = env.call("GET", "/api/me", None).await;
    assert_eq!((s.as_u16(), v), (200, json!({"read_only": false, "mirror": false, "as_of": null, "host_label": null})));
    let (s, v) = env.call_with("GET", "/api/me", None, &gate()).await;
    assert_eq!((s.as_u16(), v), (200, json!({"read_only": true, "mirror": false, "as_of": null, "host_label": null})));
    let (s, _) = env.call_with("GET", "/api/me", None, &[]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn a_gate_request_does_not_touch_the_database_sessions() {
    let env = gated().await;
    let (s, _) = env.call_with("GET", "/api/topics", None, &gate()).await;
    assert_eq!(s, 200);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn mirror_mode_makes_every_person_read_only() {
    let env = common::env_with(|c| c.mirror = true).await;
    let (s, v) = env.call("GET", "/api/me", None).await;
    assert_eq!((s.as_u16(), v), (200, json!({"read_only": true, "mirror": true, "as_of": 0, "host_label": null})));
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    assert_eq!(s, 403);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("cookie", "nier_session=abc")]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn no_get_route_writes_the_database_for_a_gate_request() {
    let env = gated().await;
    env.new_thread("job").await;
    let pool = &env.state.pool;
    let tables: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'events_fts%' AND name NOT IN ('_sqlx_migrations', 'bugs')").fetch_all(pool).await.unwrap();
    sqlx::query("CREATE TABLE test_writes (tbl TEXT NOT NULL, op TEXT NOT NULL)").execute(pool).await.unwrap();
    for table in &tables {
        for op in ["INSERT", "UPDATE", "DELETE"] {
            let sql = format!("CREATE TRIGGER test_w_{table}_{op} AFTER {op} ON {table} BEGIN INSERT INTO test_writes VALUES ('{table}', '{op}'); END");
            sqlx::query(sqlx::AssertSqlSafe(sql)).execute(pool).await.unwrap();
        }
    }
    let mut checked = 0;
    for (_, path) in spec_routes(false) {
        if ["/api/agent", "/auth", "/api/stream", "/api/stats", "/api/usage", "/api/accounts/threads", "/api/reader"].iter().any(|p| path.starts_with(p)) {
            continue;
        }
        let url = concrete(&path);
        let url = if url.contains("/raw") { format!("{url}?path=out/none") } else { url };
        env.call_with("GET", &url, None, &gate()).await;
        checked += 1;
    }
    assert!(checked > 25, "checked only {checked}");
    let writes: Vec<(String, String)> = sqlx::query_as("SELECT tbl, op FROM test_writes").fetch_all(pool).await.unwrap();
    assert!(writes.is_empty(), "GET routes wrote: {writes:?}");
    assert!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM topics WHERE kind = 'chat'").fetch_one(pool).await.unwrap() == 0);
}

#[tokio::test]
async fn the_extra_listener_serves_the_person_api_without_the_agent_api_or_sign_in() {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;
    let env = gated().await;
    env.new_thread("job").await;
    let app = nier::extra_router(env.state.clone());
    let status = |path: &str, gate_on: bool| {
        let mut req = Request::builder().method("GET").uri(path);
        if gate_on {
            req = req.header("x-nier-gate", GATE);
        }
        let app = app.clone();
        let mut req = req.body(Body::empty()).unwrap();
        req.extensions_mut().insert(axum::extract::ConnectInfo(nier::services::peer::Peer::fixed(nier::services::peer::Verdict::NotAgent)));
        async move { app.oneshot(req).await.unwrap().status().as_u16() }
    };
    assert_eq!(status("/api/topics", true).await, 200);
    assert_eq!(status("/api/health", false).await, 200);
    for path in ["/api/agent", "/api/agent/topics", "/auth/ciel?code=abc"] {
        assert_eq!(status(path, true).await, 404, "{path}");
    }
    let main = nier::router(env.state.clone());
    let req = Request::builder().method("GET").uri("/api/agent").body(Body::empty()).unwrap();
    assert_ne!(main.oneshot(req).await.unwrap().status().as_u16(), 404, "the main listener keeps the agent API");
}
