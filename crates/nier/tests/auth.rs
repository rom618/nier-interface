mod common;
use async_trait::async_trait;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use nier::services::auth::{self, Redeemed, Signin};
use nier::services::bugs::BugKind;
use nier::services::peer::{Peer, Verdict};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

struct FakeCiel {
    user: String,
    device: i64,
    active: Mutex<Vec<i64>>,
}

#[async_trait]
impl Signin for FakeCiel {
    async fn redeem(&self, code: &str) -> Result<Option<Redeemed>, String> {
        Ok((code == "good").then(|| Redeemed { user: self.user.clone(), device: self.device, name: "Firefox on Linux".into() }))
    }

    async fn active(&self, devices: &[i64]) -> Result<Vec<i64>, String> {
        let active = self.active.lock().unwrap();
        Ok(devices.iter().copied().filter(|d| active.contains(d)).collect())
    }
}

fn with_ciel(env: &mut common::Env, user: &str, device: i64, active: Vec<i64>) -> Arc<FakeCiel> {
    let fake = Arc::new(FakeCiel { user: user.into(), device, active: Mutex::new(active) });
    env.state.signin = fake.clone();
    fake
}

async fn permission(env: &common::Env, thread: i64) -> i64 {
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (5, ?, 'fake', 'nier-5', 'h', 'warm', 1, 1)").bind(thread).execute(&env.state.pool).await.unwrap();
    nier::services::pending::open(&env.state, thread, Some(5), "permission", &json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).await.unwrap()
}

#[tokio::test]
async fn health_is_open_everything_else_needs_a_person() {
    let env = common::env().await;
    let (s, _) = env.call_with("GET", "/api/health", None, &[]).await;
    assert_eq!(s, 200);
    for (m, p) in [("GET", "/api/topics"), ("GET", "/api/pending"), ("GET", "/api/search?q=x"), ("GET", "/api/stream"), ("POST", "/api/threads/1/messages")] {
        let (s, _) = env.call_with(m, p, None, &[]).await;
        assert_eq!(s, 401, "{p}");
    }
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("x-nier-client", "wrong")]).await;
    assert_eq!(s, 401);
    let (s, _) = env.call("GET", "/api/topics", None).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn uc_nier_5_answer_needs_a_person_and_workers_are_refused_and_reported() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let id = permission(&env, t).await;
    let path = format!("/api/pending/{id}/answer");
    let body = Some(json!({"allow": true}));
    let (s, _) = env.call_with("POST", &path, body.clone(), &[]).await;
    assert_eq!(s, 401);
    let (s, _) = env.call_with("POST", &path, body.clone(), &[("x-nier-worker", "some-token")]).await;
    assert_eq!(s, 403);
    let (s, _) = env.call_with("POST", &path, body.clone(), &[("x-nier-worker", "some-token"), ("x-nier-client", common::CLIENT_TOKEN)]).await;
    assert_eq!(s, 403);
    assert_eq!(env.sink.count_of(BugKind::AnswerFromWorker), 1);
    assert_eq!(nier::db::bugs::count_of(&env.state.pool, "nier:AnswerFromWorker").await.unwrap(), 2);
    let (s, v) = env.call("POST", &path, body).await;
    assert_eq!((s, v["answered"].as_bool()), (StatusCode::OK, Some(true)));
}

#[tokio::test]
async fn pending_list_and_answer_errors() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let id = permission(&env, t).await;
    let (_, list) = env.call("GET", "/api/pending", None).await;
    assert_eq!(list[0]["id"], id);
    assert_eq!(list[0]["kind"], "permission");
    assert_eq!(list[0]["payload"]["tool_input"]["command"], "ls");
    let (s, _) = env.call("POST", "/api/pending/999/answer", Some(json!({"allow": true}))).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("POST", &format!("/api/pending/{id}/answer"), Some(json!({}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", &format!("/api/pending/{id}/answer"), Some(json!({"allow": false}))).await;
    assert_eq!(s, 200);
    let (s, _) = env.call("POST", &format!("/api/pending/{id}/answer"), Some(json!({"allow": true}))).await;
    assert_eq!(s, 409);
    let (_, list) = env.call("GET", "/api/pending", None).await;
    assert!(list.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn sign_in_with_ciel_gives_a_session_cookie() {
    let mut env = common::env().await;
    with_ciel(&mut env, "person", 42, vec![42]);
    let res = env.app().oneshot(Request::get("/auth/ciel?code=good").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(res.headers()[header::LOCATION], "/");
    let set_cookie = res.headers()[header::SET_COOKIE].to_str().unwrap().to_string();
    assert!(set_cookie.starts_with("nier_session=") && set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Strict"));
    let cookie = set_cookie.split(';').next().unwrap().to_string();
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("cookie", &cookie)]).await;
    assert_eq!(s, 200);
    let t = env.new_thread("job").await;
    let id = permission(&env, t).await;
    let (s, _) = env.call_with("POST", &format!("/api/pending/{id}/answer"), Some(json!({"allow": true})), &[("cookie", &cookie)]).await;
    assert_eq!(s, 200);
    let answered_by: String = sqlx::query_scalar("SELECT answered_by_session FROM pending WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(answered_by.len(), 64);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("cookie", "nier_session=forged")]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn sign_in_refuses_bad_code_and_other_users() {
    let mut env = common::env().await;
    with_ciel(&mut env, "work", 7, vec![7]);
    let (s, _) = env.call_with("GET", "/auth/ciel?code=bad", None, &[]).await;
    assert_eq!(s, 401);
    let (s, _) = env.call_with("GET", "/auth/ciel?code=good", None, &[]).await;
    assert_eq!(s, 403);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn removed_ciel_devices_lose_their_session() {
    let mut env = common::env().await;
    let fake = with_ciel(&mut env, "person", 42, vec![42]);
    let token = auth::sign_in(&env.state, "good").await.unwrap();
    let cookie = format!("nier_session={token}");
    assert_eq!(auth::reconcile(&env.state).await.unwrap(), 0);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("cookie", &cookie)]).await;
    assert_eq!(s, 200);
    fake.active.lock().unwrap().clear();
    assert_eq!(auth::reconcile(&env.state).await.unwrap(), 1);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("cookie", &cookie)]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn sign_in_is_off_without_a_signin_user_and_ciel_without_a_url() {
    let mut env = common::env_with(|c| c.signin_user = None).await;
    with_ciel(&mut env, "person", 42, vec![42]);
    let (s, v) = env.call_with("GET", "/auth/ciel?code=good", None, &[]).await;
    assert_eq!(s, 403, "{v}");
    let off = auth::CielSignin::new(None);
    assert_eq!(auth::Signin::redeem(&off, "good").await.unwrap_err(), "NIER_CIEL_URL is not set");
    assert_eq!(auth::Signin::active(&off, &[1]).await.unwrap_err(), "NIER_CIEL_URL is not set");
}

fn agent() -> Peer {
    Peer::fixed(Verdict::Agent { pid: 4242, pane_comm: "claude".into() })
}

#[tokio::test]
async fn the_client_token_from_an_agent_process_is_refused_and_reported() {
    let env = common::env().await;
    let thread = env.new_thread("t").await;
    let (s, v) = env.call_from("GET", "/api/topics", None, &[("x-nier-client", common::CLIENT_TOKEN)], Some(agent())).await;
    assert_eq!(s, 403, "{v}");
    assert!(v.to_string().contains("agent's process"), "{v}");
    assert_eq!(env.sink.count_of(BugKind::ClientTokenFromAgent), 1);
    let before = env.call("GET", &format!("/api/threads/{thread}/events?limit=1"), None).await.0;
    assert_eq!(before, 200);
    let (s, v) = env.call_from("POST", &format!("/api/threads/{thread}/engine"), Some(json!({"engine": "pi"})), &[("x-nier-client", common::CLIENT_TOKEN)], Some(agent())).await;
    assert_eq!(s, 403, "{v}");
    assert!(v.to_string().contains("agent's process"), "{v}");
    assert_eq!(nier::db::bugs::count_of(&env.state.pool, "nier:ClientTokenFromAgent").await.unwrap(), 2);
    let engine: String = sqlx::query_scalar("SELECT engine FROM threads WHERE id = ?").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(engine, "claude-code");
}

#[tokio::test]
async fn an_unknown_peer_or_no_connection_info_refuses_the_client_token() {
    let env = common::env().await;
    let headers = [("x-nier-client", common::CLIENT_TOKEN)];
    let (s, v) = env.call_from("GET", "/api/topics", None, &headers, Some(Peer::fixed(Verdict::Unknown("no socket".into())))).await;
    assert_eq!(s, 403, "{v}");
    assert!(v.to_string().contains("could not tell"), "{v}");
    assert_eq!(env.sink.count_of(BugKind::ClientTokenFromAgent), 1);
    let (s, _) = env.call_from("GET", "/api/topics", None, &headers, None).await;
    assert_eq!(s, 403);
    assert_eq!(nier::db::bugs::count_of(&env.state.pool, "nier:ClientTokenFromAgent").await.unwrap(), 2);
}

#[tokio::test]
async fn a_cookie_session_is_not_checked_but_the_gate_header_is() {
    let mut env = common::env_with(|c| c.gate_secret = Some("gate-secret-0123456789abcdef".into())).await;
    with_ciel(&mut env, "person", 42, vec![42]);
    let token = auth::sign_in(&env.state, "good").await.unwrap();
    let cookie = format!("nier_session={token}");
    let (s, _) = env.call_from("GET", "/api/topics", None, &[("cookie", &cookie)], Some(agent())).await;
    assert_eq!(s, 200);
    let (s, _) = env.call_from("GET", "/api/topics", None, &[("x-nier-gate", "gate-secret-0123456789abcdef")], Some(agent())).await;
    assert_eq!(s, 403);
}

#[tokio::test]
async fn agent_routes_with_a_worker_key_ignore_the_peer() {
    let env = common::env().await;
    let key = nier::services::agent_keys::create(&env.state.pool, "writer", "write").await.unwrap();
    let req = Request::builder().uri("/api/agent/topics").header("authorization", format!("Bearer {key}")).extension(ConnectInfo(agent())).body(Body::empty()).unwrap();
    let res = env.app().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}
