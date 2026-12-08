mod common;
use nier::cli::hook;
use nier::cli::uclient::SocketCaller;
use nier::db::{now_ms, pending as pq};
use nier::services::pending::{self, AnswerIn};
use nier::services::{items, live, workers};
use serde_json::{Value, json};
use std::time::Duration;

async fn warm(env: &common::Env, name: &str) -> (i64, i64, String) {
    let thread = env.new_thread(name).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(s, 200);
    env.wait_events(thread, 2).await;
    let worker: i64 = sqlx::query_scalar("SELECT id FROM workers WHERE thread_id = ? ORDER BY id DESC LIMIT 1").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    let spec = env.engine.spec(&format!("nier-{worker}")).unwrap();
    let token = spec.env.iter().find(|(k, _)| k == "NIER_WORKER_TOKEN").unwrap().1.clone();
    (thread, worker, token)
}

async fn left_open(env: &common::Env, thread: i64, worker: i64, kind: &str, payload: &Value) -> i64 {
    let id = pq::insert(&env.state.pool, thread, Some(worker), kind, &payload.to_string(), now_ms()).await.unwrap();
    items::mirror_pending(&env.state, thread, id, kind, payload).await.unwrap();
    id
}

fn restarted(env: &common::Env) -> nier::AppState {
    nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone())
}

async fn item_of(env: &common::Env, pending_id: i64) -> nier::db::items::ItemRow {
    nier::db::items::by_pending(&env.state.pool, pending_id).await.unwrap().unwrap()
}

async fn key_live(env: &common::Env, worker: i64) -> bool {
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_keys WHERE name = ? AND revoked IS NULL").bind(format!("worker-{worker}")).fetch_one(&env.state.pool).await.unwrap() == 1
}

fn notices(events: &[Value]) -> Vec<String> {
    events.iter().filter(|e| e["kind"] == "notice").map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_permission_held_across_a_restart_stays_open_and_its_answer_reaches_the_hook_that_asks_again() {
    let env = common::env().await;
    let (thread, worker, token) = warm(&env, "job").await;
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf build"}, "session_id": "s"});
    let id = left_open(&env, thread, worker, "permission", &payload).await;
    let fresh = restarted(&env);
    let socket = env.dir.path().join("restarted.sock");
    let c = SocketCaller { socket: socket.clone(), token };
    let stdin = payload.to_string();
    let hook_run = tokio::spawn(async move { hook::run_with(&stdin, &c, Duration::from_millis(20), Duration::from_secs(20)).await });
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!hook_run.is_finished(), "the hook keeps asking while Nier is down");
    workers::rebuild(&fresh).await.unwrap();
    assert!(fresh.workers.get(thread).is_some());
    let served = fresh.clone();
    let path = socket.clone();
    tokio::spawn(async move { nier::internal::serve_at(served, &path).await.unwrap() });
    for _ in 0..400 {
        if fresh.pending_waiters.holds(id) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(fresh.pending_waiters.holds(id), "the hook came back to the same pending");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM pending").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(rows, 1);
    assert_eq!(pending::expire_unheld(&fresh).await.unwrap(), 0);
    assert_eq!(item_of(&env, id).await.state, "open");
    let thread_row = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap();
    assert_eq!(live::thread_live(&fresh, &thread_row).await.unwrap(), "blocked_on_you");
    assert!(key_live(&env, worker).await, "a reattached worker keeps its agent key");
    nier::services::agent_keys::revoke_orphan_worker_keys(&env.state.pool).await.unwrap();
    assert!(key_live(&env, worker).await, "the sweep revokes only keys of dead workers");
    let out = pending::answer(&fresh, id, AnswerIn { allow: Some(true), ..Default::default() }, "sess").await.unwrap();
    assert!(out.delivered);
    let decision = hook_run.await.unwrap();
    assert_eq!(decision["hookSpecificOutput"]["decision"]["behavior"], "allow");
    assert_eq!(item_of(&env, id).await.state, "closed");
}

#[tokio::test]
async fn a_dead_worker_expires_its_permission_and_form_but_not_a_plain_question() {
    let env = common::env().await;
    let (thread, worker, _) = warm(&env, "job").await;
    let perm = left_open(&env, thread, worker, "permission", &json!({"tool_name": "Bash", "tool_input": {"command": "rm -rf build", "description": "Remove the build folder"}})).await;
    let form_payload = pending::ask_form(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [{"question": "Which db?", "header": "DB", "options": [{"label": "pg"}]}]}})).unwrap();
    let form = left_open(&env, thread, worker, "question", &form_payload).await;
    let plain = left_open(&env, thread, worker, "question", &json!({"verb": "question", "text": "Ship it?", "choices": ["y", "n"]})).await;
    env.engine.die(&format!("nier-{worker}"));
    let fresh = restarted(&env);
    workers::rebuild(&fresh).await.unwrap();
    assert_eq!(fresh.workers.len(), 0);
    assert!(!key_live(&env, worker).await);
    for id in [perm, form] {
        let row = pq::get(&env.state.pool, id).await.unwrap().unwrap();
        assert!(row.answered.is_some(), "pending {id} expired");
        let item = item_of(&env, id).await;
        assert_eq!((item.state.as_str(), item.closed_line.as_deref()), ("closed", Some("expired")));
    }
    assert_eq!(item_of(&env, plain).await.state, "open", "a plain question is answered by a message, which starts a new worker");
    let shown = notices(&env.events(thread).await);
    assert!(shown.contains(&pending::expired_notice("Remove the build folder", pending::WHY_WORKER_DEAD)), "{shown:?}");
    assert!(shown.contains(&pending::expired_notice("Which db?", pending::WHY_WORKER_DEAD)), "{shown:?}");
    let (s, _) = env.call("POST", &format!("/api/items/{}/answer", item_of(&env, perm).await.id), Some(json!({"choice": "allow"}))).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn a_restart_whose_hook_never_comes_back_expires_the_permission_and_unblocks_the_thread() {
    let env = common::env().await;
    let (thread, worker, _) = warm(&env, "job").await;
    let id = left_open(&env, thread, worker, "permission", &json!({"tool_name": "Bash", "tool_input": {"command": "make deploy"}})).await;
    let fresh = restarted(&env);
    workers::rebuild(&fresh).await.unwrap();
    assert!(fresh.workers.get(thread).is_some());
    assert_eq!(item_of(&env, id).await.state, "open", "kept while its hook may still come back");
    assert!(key_live(&env, worker).await);
    assert_eq!(pending::expire_unheld(&fresh).await.unwrap(), 1);
    assert_eq!(pq::count_open_for_thread(&env.state.pool, thread).await.unwrap(), 0);
    let thread_row = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap();
    assert_ne!(live::thread_live(&fresh, &thread_row).await.unwrap(), "blocked_on_you");
    let shown = notices(&env.events(thread).await);
    assert!(shown.contains(&pending::expired_notice("Run Bash: make deploy", pending::WHY_NOT_ASKED_AGAIN)), "{shown:?}");
}
