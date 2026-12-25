mod common;
use nier::cli::agent_key;
use nier::db::workers as workers_q;
use nier::services::agent_keys;
use nier::services::bugs::BugKind;
use nier::services::buttons;
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

async fn keys(env: &common::Env) -> (String, String) {
    let w = agent_keys::create(&env.state.pool, "writer", "write").await.unwrap();
    let r = agent_keys::create(&env.state.pool, "reader", "read").await.unwrap();
    (w, r)
}

async fn call(env: &common::Env, key: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let auth = format!("Bearer {key}");
    let (s, v) = env.call_with(method, path, body, &[("authorization", auth.as_str())]).await;
    (s.as_u16(), v)
}

async fn topic(env: &common::Env, name: &str, kind: &str) -> i64 {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": kind}))).await;
    t["id"].as_i64().unwrap()
}

async fn writes(env: &common::Env) -> Vec<Value> {
    let (s, v) = env.call("GET", "/api/agent-writes", None).await;
    assert_eq!(s, 200);
    v.as_array().unwrap().clone()
}

#[tokio::test]
async fn uc_agent_1_keys_are_required_scoped_and_revocable() {
    let env = common::env().await;
    let (w, r) = keys(&env).await;
    let (s, v) = env.call_with("GET", "/api/agent/topics", None, &[]).await;
    assert_eq!(s, 401);
    assert!(v["hint"].as_str().unwrap().contains("Bearer"));
    assert_eq!(call(&env, "wrong", "GET", "/api/agent/topics", None).await.0, 401);
    let (s, _) = env.call("GET", "/api/agent/topics", None).await;
    assert_eq!(s, 401);
    assert_eq!(call(&env, &r, "GET", "/api/agent/topics", None).await.0, 200);
    let (s, v) = call(&env, &r, "POST", "/api/agent/topics", Some(json!({"name": "x", "kind": "task"}))).await;
    assert_eq!(s, 403);
    assert!(v["hint"].as_str().unwrap().contains("consent"));
    assert_eq!(call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "x", "kind": "task"}))).await.0, 200);
    agent_keys::revoke(&env.state.pool, "writer").await.unwrap();
    assert_eq!(call(&env, &w, "GET", "/api/agent/topics", None).await.0, 401);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (s, _) = env.call_with("GET", "/api/topics", None, &[("authorization", &format!("Bearer {r}"))]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn uc_agent_2_destructive_routes_plan_without_dry_run_false() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    let area = topic(&env, "dots", "area").await;
    for (path, body) in [
        (format!("/api/agent/topics/{a}/rename"), json!({"name": "renamed"})),
        (format!("/api/agent/topics/{a}/archive"), json!({})),
        (format!("/api/agent/topics/{a}/merge"), json!({"into": "beta"})),
        (format!("/api/agent/topics/{b}/move"), json!({"area": "dots"})),
        (format!("/api/agent/topics/{a}/rename"), json!({"name": "renamed", "dry_run": true})),
    ] {
        let (s, v) = call(&env, &w, "POST", &path, Some(body)).await;
        assert_eq!(s, 200, "{path} {v}");
        assert_eq!((v["dry_run"].as_bool(), v["changed"].as_bool()), (Some(true), Some(true)), "{path}");
        assert!(v["hint"].as_str().unwrap().contains("dry_run false"));
        assert!(!v["plan"].as_array().unwrap().is_empty());
    }
    let (s, v) = call(&env, &w, "POST", "/api/agent/sort/propose", None).await;
    assert_eq!((s, v["dry_run"].as_bool(), v["inputs"].as_i64()), (200, Some(true), Some(3)));
    let (_, runs) = call(&env, &w, "GET", "/api/agent/sort/runs", None).await;
    assert!(runs.as_array().unwrap().is_empty());
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let names: Vec<&str> = list.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"alpha") && names.contains(&"beta"));
    assert!(list.as_array().unwrap().iter().all(|t| t["state"] == "active"));
    assert!(writes(&env).await.is_empty());
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/topics/{a}/rename"), Some(json!({"name": "x", "dry-run": false}))).await;
    assert_eq!(s, 400);
    assert!(v["error"].as_str().unwrap().contains("dry-run"));
    let (s, _) = call(&env, &w, "POST", &format!("/api/agent/topics/{a}/rename"), Some(json!({"name": "x", "dry_run": "no"}))).await;
    assert_eq!(s, 400);
    let (s, _) = call(&env, &w, "POST", &format!("/api/agent/topics/{b}/move"), Some(json!({"area": "alpha", "dry_run": false}))).await;
    assert_eq!(s, 400);
    let _ = area;
}

fn topics_sent(rx: &mut tokio::sync::broadcast::Receiver<nier::services::stream::StreamMsg>) -> usize {
    std::iter::from_fn(|| rx.try_recv().ok()).filter(|m| matches!(m, nier::services::stream::StreamMsg::Topics)).count()
}

#[tokio::test]
async fn uc_agent_8b_a_created_or_split_topic_tells_the_clients_to_reload_topics() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let mut rx = env.state.bus.subscribe();
    let (s, v) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "alpha", "kind": "task"}))).await;
    assert_eq!(s, 200, "{v}");
    let a = v["topic"]["id"].as_i64().unwrap();
    assert_eq!(topics_sent(&mut rx), 1, "agent create");
    let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": "beta", "kind": "task"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(topics_sent(&mut rx), 1, "person create");
    let (s, v) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "alpha", "kind": "task"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(topics_sent(&mut rx), 0, "an existing topic changes nothing");
    let thread = nier::db::topics::threads_of_topic(&env.state.pool, a).await.unwrap()[0].id;
    let (s, v) = env.call("POST", &format!("/api/topics/{a}/split"), Some(json!({"parts": [{"name": "gamma", "threads": [thread]}], "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(topics_sent(&mut rx), 1, "split");
}

#[tokio::test]
async fn uc_agent_8_every_applied_topic_change_tells_the_clients_to_reload_topics() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    let c = topic(&env, "gamma", "task").await;
    let d = topic(&env, "dots", "area").await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "second", "kind": "area", "parent_topic": d}))).await;
    let second = t["threads"][1]["id"].as_i64().unwrap();
    let mut rx = env.state.bus.subscribe();
    let post = async |path: String, body: Value| {
        let (s, v) = call(&env, &w, "POST", &path, Some(body)).await;
        assert_eq!(s, 200, "{path} {v}");
        v
    };
    post(format!("/api/agent/topics/{a}/rename"), json!({"name": "renamed"})).await;
    assert_eq!(topics_sent(&mut rx), 0, "a dry run changes nothing");
    post(format!("/api/agent/topics/{a}/rename"), json!({"name": "renamed", "dry_run": false})).await;
    assert_eq!(topics_sent(&mut rx), 1, "rename");
    nier::services::topic_change::apply(&env.state, c, nier::services::topic_change::Change::Kind("area".into()), "test", None, false).await.unwrap();
    assert_eq!(topics_sent(&mut rx), 1, "kind");
    post(format!("/api/agent/topics/{c}/archive"), json!({"dry_run": false})).await;
    assert_eq!(topics_sent(&mut rx), 1, "archive");
    env.call("POST", &format!("/api/topics/{c}/unarchive"), None).await;
    assert_eq!(topics_sent(&mut rx), 1, "unarchive");
    post(format!("/api/agent/threads/{second}/move"), json!({"to": "beta", "dry_run": false})).await;
    assert_eq!(topics_sent(&mut rx), 1, "move thread");
    post(format!("/api/agent/topics/{b}/merge"), json!({"into": "gamma", "dry_run": false})).await;
    assert_eq!(topics_sent(&mut rx), 1, "merge");
    let moved = post(format!("/api/agent/topics/{c}/move"), json!({"area": "dots", "dry_run": false})).await["id"].as_i64().unwrap();
    assert_eq!(topics_sent(&mut rx), 1, "thread of");
    post(format!("/api/agent/undo/{moved}"), json!({"dry_run": false})).await;
    assert_eq!(topics_sent(&mut rx), 1, "undo");
}

#[tokio::test]
async fn uc_agent_3_real_writes_and_failures_are_logged_with_key_and_summary() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let a = topic(&env, "alpha", "task").await;
    topic(&env, "taken", "task").await;
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/topics/{a}/rename"), Some(json!({"name": "renamed", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let applied = v["id"].as_i64().unwrap();
    assert!(v["hint"].as_str().unwrap().contains(&format!("/api/agent/undo/{applied}")));
    let (s, _) = call(&env, &w, "POST", &format!("/api/agent/topics/{a}/rename"), Some(json!({"name": "taken", "dry_run": false}))).await;
    assert_eq!(s, 409);
    call(&env, &w, "POST", &format!("/api/agent/topics/{a}/rename"), Some(json!({"name": "again"}))).await;
    let log = writes(&env).await;
    assert_eq!(log.len(), 2);
    assert_eq!((log[0]["status"].as_i64(), log[0]["key_name"].as_str()), (Some(409), Some("writer")));
    assert!(log[0]["summary"].as_str().unwrap().starts_with("failed:"));
    assert_eq!((log[1]["status"].as_i64(), log[1]["applied_id"].as_i64()), (Some(200), Some(applied)));
    assert!(log[1]["summary"].as_str().unwrap().contains("renamed to renamed"));
    assert_eq!(log[1]["route"], "POST /api/agent/topics/{reference}/rename");
    let (_, via_agent) = call(&env, &w, "GET", "/api/agent/writes?limit=1", None).await;
    assert_eq!(via_agent.as_array().unwrap().len(), 1);
    let (_, applied_list) = call(&env, &w, "GET", "/api/agent/sort/applied", None).await;
    assert_eq!(applied_list[0]["actor"], "agent:writer");
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/undo/{applied}"), Some(json!({"dry_run": false}))).await;
    assert_eq!((s, v["undone"].as_bool()), (200, Some(true)));
    let (_, t) = call(&env, &w, "GET", &format!("/api/agent/topics/{a}"), None).await;
    assert_eq!(t["name"], "alpha");
}

#[tokio::test]
async fn uc_agent_4_no_route_answers_pending_items_or_runs_scripts() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let t = topic(&env, "alpha", "task").await;
    let mk = |kind: &str| nier::db::items::NewItem { kind: kind.into(), short: kind.into(), text: kind.into(), topic_id: Some(t), allow_other: true, cmd: (kind == "script").then(|| "/bin/true".into()), ..Default::default() };
    let mut ids = Vec::new();
    for kind in ["question", "permission", "script", "decision", "proposal"] {
        ids.push((kind, nier::services::items::create(&env.state, mk(kind)).await.unwrap().id));
    }
    for (kind, id) in &ids {
        for (method, path) in [("POST", format!("/api/agent/items/{id}/answer")), ("POST", format!("/api/agent/items/{id}/run")), ("POST", format!("/api/agent/items/{id}/dismiss")), ("PUT", format!("/api/agent/items/{id}"))] {
            let (s, _) = call(&env, &w, method, &path, Some(json!({"choice": "allow"}))).await;
            assert!(s == 404 || s == 405, "{kind} {method} {path} answered {s}");
        }
    }
    for (kind, id) in &ids {
        let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({"note": "handled elsewhere"}))).await;
        assert_eq!((s, v["changed"].as_bool(), v["item"]["state"].as_str()), (200, Some(true), Some("closed")), "{kind}");
        assert_eq!(v["item"]["closed_line"], "closed by the agent: handled elsewhere", "{kind}");
        let row = nier::db::items::get(&env.state.pool, *id).await.unwrap().unwrap();
        assert!(row.run_state.is_none() && row.choice.is_none() && row.exit_code.is_none(), "{kind} must only be closed");
    }
    for (kind, id) in &ids {
        let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/reopen"), Some(json!({}))).await;
        assert_eq!((s, v["item"]["state"].as_str()), (200, Some("open")), "{kind}");
    }
    for path in ["/api/agent/pending", "/api/agent/pending/1/answer", "/api/agent/retention", "/api/agent/migrate"] {
        for method in ["GET", "POST"] {
            let (s, _) = call(&env, &w, method, path, Some(json!({}))).await;
            assert!(s == 404 || s == 405, "{method} {path} answered {s}");
        }
    }
    let (_, open) = env.call("GET", &format!("/api/items?topic={t}"), None).await;
    assert_eq!(open.as_array().unwrap().iter().filter(|i| i["state"] == "open").count(), 5);
}

#[tokio::test]
async fn items_create_close_and_reopen_for_later_and_check_only() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let t = topic(&env, "alpha", "task").await;
    let (s, v) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": "alpha", "kind": "later", "text": "check the backup", "owner": "person"}))).await;
    assert_eq!((s, v["changed"].as_bool()), (200, Some(true)), "{v}");
    let id = v["item"]["id"].as_i64().unwrap();
    let (_, again) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": "alpha", "kind": "later", "text": " check the backup ", "owner": "person"}))).await;
    assert_eq!((again["changed"].as_bool(), again["item"]["id"].as_i64()), (Some(false), Some(id)));
    let (_, folded) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": "alpha", "kind": "later", "text": "Check  the\nbackup", "owner": "person"}))).await;
    assert_eq!((folded["changed"].as_bool(), folded["item"]["id"].as_i64()), (Some(false), Some(id)), "case and spaces do not make a new item");
    let (_, check) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": t.to_string(), "kind": "check", "text": "check the backup", "owner": "person"}))).await;
    assert_eq!(check["changed"], true);
    for bad in [json!({"topic": "alpha", "kind": "question", "text": "x", "owner": "person"}), json!({"topic": "alpha", "kind": "later", "text": " ", "owner": "person"}), json!({"topic": "alpha", "kind": "later", "text": "x".repeat(2001), "owner": "person"})] {
        assert_eq!(call(&env, &w, "POST", "/api/agent/items", Some(bad)).await.0, 400);
    }
    assert_eq!(call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": "nope", "kind": "later", "text": "x", "owner": "person"}))).await.0, 404);
    let (_, listed) = call(&env, &w, "GET", &format!("/api/agent/items?topic=alpha&kind=later"), None).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let (_, global) = call(&env, &w, "GET", "/api/agent/items", None).await;
    assert_eq!(global.as_array().unwrap().len(), 2);
    assert_eq!(call(&env, &w, "GET", "/api/agent/items?state=weird", None).await.0, 400);
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({"note": "verified"}))).await;
    assert_eq!((s, v["changed"].as_bool(), v["item"]["state"].as_str()), (200, Some(true), Some("closed")));
    assert_eq!(v["item"]["closed_line"], "closed by the agent: verified");
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({}))).await;
    assert_eq!(v["changed"], false);
    let (_, closed) = call(&env, &w, "GET", "/api/agent/items?state=closed", None).await;
    assert_eq!(closed.as_array().unwrap().len(), 1);
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/reopen"), None).await;
    assert_eq!((s, v["changed"].as_bool(), v["item"]["state"].as_str()), (200, Some(true), Some("open")));
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/reopen"), None).await;
    assert_eq!(v["changed"], false);
    assert_eq!(call(&env, &w, "POST", "/api/agent/items/999/close", Some(json!({}))).await.0, 404);
    assert_eq!(writes(&env).await.len(), 13);
}

#[tokio::test]
async fn items_close_refuses_laposte_and_imported_todo_lines() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let t = topic(&env, "alpha", "task").await;
    let mail = nier::db::items::NewItem { kind: "later".into(), short: "mail".into(), text: "mail".into(), topic_id: Some(t), laposte_mid: Some("m1".into()), ..Default::default() };
    let todo = nier::db::items::NewItem { kind: "later".into(), short: "todo".into(), text: "todo".into(), topic_id: Some(t), source_file: Some("topics/x.md".into()), source_line: Some(3), source_text: Some("todo".into()), ..Default::default() };
    for n in [mail, todo] {
        let id = nier::services::items::create(&env.state, n).await.unwrap().id;
        for (path, body) in [("close", json!({})), ("reopen", json!({})), ("update", json!({"text": "new"}))] {
            let (s, _) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/{path}"), Some(body)).await;
            assert_eq!(s, 403, "{path} {id}");
        }
    }
}

#[tokio::test]
async fn item_dry_runs_answer_like_the_real_call() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let t = topic(&env, "alpha", "task").await;
    let add = |topic: &str, kind: &str, text: &str, dry: bool| json!({"topic": topic, "kind": kind, "text": text, "owner": "person", "dry_run": dry});
    assert_eq!(call(&env, &w, "POST", "/api/agent/items", Some(add("nope", "later", "x", false))).await.0, 404);
    assert_eq!(call(&env, &w, "POST", "/api/agent/items", Some(add("nope", "later", "x", true))).await.0, 404);
    assert_eq!(call(&env, &w, "POST", "/api/agent/items", Some(add("alpha", "question", "x", true))).await.0, 400);
    assert_eq!(call(&env, &w, "POST", "/api/agent/items", Some(add("alpha", "later", " ", true))).await.0, 400);
    let (_, v) = call(&env, &w, "POST", "/api/agent/items", Some(add("alpha", "later", "same words", false))).await;
    let id = v["item"]["id"].as_i64().unwrap();
    let (s, v) = call(&env, &w, "POST", "/api/agent/items", Some(add("alpha", "later", "same words", true))).await;
    assert_eq!((s, v["changed"].as_bool(), v["item"]["id"].as_i64()), (200, Some(false), Some(id)), "{v}");
    assert!(v["plan"].is_null() && v["hint"].is_string(), "{v}");
    assert_eq!(call(&env, &w, "POST", "/api/agent/items/999/close", Some(json!({"dry_run": true}))).await.0, 404);
    let mail = nier::db::items::NewItem { kind: "later".into(), short: "mail".into(), text: "mail".into(), topic_id: Some(t), laposte_mid: Some("m1".into()), ..Default::default() };
    let mid = nier::services::items::create(&env.state, mail).await.unwrap().id;
    assert_eq!(call(&env, &w, "POST", &format!("/api/agent/items/{mid}/close"), Some(json!({"dry_run": true}))).await.0, 403);
    assert_eq!(call(&env, &w, "POST", &format!("/api/agent/items/{id}/update"), Some(json!({"dry_run": true}))).await.0, 400);
    assert_eq!(call(&env, &w, "POST", &format!("/api/agent/items/{id}/update"), Some(json!({"topic": "nope", "dry_run": true}))).await.0, 404);
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/reopen"), Some(json!({"dry_run": true}))).await;
    assert_eq!((s, v["plan"].is_null()), (200, true), "{v}");
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({"dry_run": true}))).await;
    assert_eq!((s, v["plan"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
    let (_, v) = call(&env, &w, "GET", "/api/agent/items?state=open", None).await;
    assert_eq!(v.as_array().unwrap().len(), 1);
    let n = writes(&env).await.len();
    call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({"dry_run": false}))).await;
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({"dry_run": true}))).await;
    assert!(v["plan"].is_null() && v["hint"].as_str().unwrap().contains("already closed"), "{v}");
    assert_eq!(call(&env, &w, "POST", &format!("/api/agent/items/{id}/update"), Some(json!({"text": "new", "dry_run": true}))).await.0, 409);
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/reopen"), Some(json!({"dry_run": true}))).await;
    assert_eq!(v["plan"].as_array().map(Vec::len), Some(1), "{v}");
    let (_, v) = call(&env, &w, "GET", "/api/agent/items?state=open", None).await;
    assert!(v.as_array().unwrap().is_empty());
    assert_eq!(writes(&env).await.len(), n + 1);
}

async fn add_item(env: &common::Env, w: &str, topic: &str, text: &str) -> i64 {
    let (_, v) = call(env, w, "POST", "/api/agent/items", Some(json!({"topic": topic, "kind": "later", "text": text, "owner": "person"}))).await;
    v["item"]["id"].as_i64().unwrap()
}

async fn undo(env: &common::Env, w: &str, id: i64, dry: bool) -> (u16, Value) {
    call(env, w, "POST", &format!("/api/agent/undo/{id}"), Some(json!({"dry_run": dry}))).await
}

async fn item(env: &common::Env, w: &str, id: i64) -> Value {
    let (_, v) = call(env, w, "GET", "/api/agent/items?state=closed&limit=100", None).await;
    let (_, o) = call(env, w, "GET", "/api/agent/items?limit=100", None).await;
    v.as_array().unwrap().iter().chain(o.as_array().unwrap()).find(|i| i["id"].as_i64() == Some(id)).unwrap().clone()
}

#[tokio::test]
async fn items_close_and_reopen_answer_an_undoable_id() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    let id = add_item(&env, &w, "alpha", "check the backup").await;
    let close = format!("/api/agent/items/{id}/close");
    let reopen = format!("/api/agent/items/{id}/reopen");
    let (s, v) = call(&env, &w, "POST", &close, Some(json!({"note": "done it"}))).await;
    let a = v["id"].as_i64().unwrap_or_else(|| panic!("{v}"));
    assert_eq!(s, 200);
    assert!(v["hint"].as_str().unwrap().contains(&format!("/api/agent/undo/{a}")), "{v}");
    assert_eq!(writes(&env).await[0]["applied_id"].as_i64(), Some(a));
    let (_, list) = call(&env, &w, "GET", "/api/agent/sort/applied", None).await;
    assert_eq!((list[0]["action"].as_str(), list[0]["target"].as_str()), (Some("item_close"), Some(id.to_string().as_str())), "{list}");
    let (s, v) = undo(&env, &w, a, true).await;
    assert_eq!((s, v["changes"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
    assert_eq!(item(&env, &w, id).await["state"], "closed");
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!((s, v["undone"].as_bool()), (200, Some(true)), "{v}");
    let it = item(&env, &w, id).await;
    assert_eq!((it["state"].as_str(), it["closed_line"].is_null()), (Some("open"), true), "{it}");
    assert_eq!(undo(&env, &w, a, false).await.0, 409);
    let (_, v) = call(&env, &w, "POST", &close, Some(json!({"note": "again"}))).await;
    let a2 = v["id"].as_i64().unwrap();
    let line = item(&env, &w, id).await["closed_line"].clone();
    let (_, v) = call(&env, &w, "POST", &close, Some(json!({}))).await;
    assert!(v["id"].is_null() && v["changed"] == false, "{v}");
    let (_, v) = call(&env, &w, "POST", &reopen, Some(json!({}))).await;
    let b = v["id"].as_i64().unwrap();
    let (s, v) = undo(&env, &w, a2, false).await;
    assert_eq!(s, 409);
    assert!(v["error"].as_str().unwrap_or_default().contains(&b.to_string()) || v.to_string().contains(&b.to_string()), "{v}");
    let (s, v) = undo(&env, &w, b, false).await;
    assert_eq!(s, 200, "{v}");
    let it = item(&env, &w, id).await;
    assert_eq!((it["state"].as_str(), &it["closed_line"]), (Some("closed"), &line), "{it}");
    let (s, _) = undo(&env, &w, a2, false).await;
    assert_eq!(s, 200);
    assert_eq!(item(&env, &w, id).await["state"], "open");
}

#[tokio::test]
async fn item_undo_restores_a_selected_item_and_refuses_when_it_changed_since() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    let id = add_item(&env, &w, "alpha", "pick one").await;
    nier::db::items::select(&env.state.pool, id, Some("done"), Some("my note"), 1).await.unwrap();
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({}))).await;
    let a = v["id"].as_i64().unwrap();
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!(s, 200, "{v}");
    let row = nier::db::items::get(&env.state.pool, id).await.unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.choice.as_deref(), row.note.as_deref(), row.closed_line), ("selected", Some("done"), Some("my note"), None));
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({}))).await;
    let a = v["id"].as_i64().unwrap();
    nier::db::items::reopen(&env.state.pool, id, 2).await.unwrap();
    nier::db::items::dismiss(&env.state.pool, id, nier::db::items::By::Person, 3).await.unwrap();
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("changed since"), "{v}");
}

#[tokio::test]
async fn an_item_change_does_not_block_a_topic_undo() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    let id = add_item(&env, &w, "alpha", "x").await;
    call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({}))).await;
    let (_, v) = call(&env, &w, "POST", "/api/agent/topics/alpha/rename", Some(json!({"name": "beta", "dry_run": false}))).await;
    let r = v["id"].as_i64().unwrap_or_else(|| panic!("{v}"));
    let (s, v) = undo(&env, &w, r, false).await;
    assert_eq!(s, 200, "{v}");
}

#[tokio::test]
async fn items_update_answers_an_undoable_id() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    topic(&env, "beta", "task").await;
    let id = add_item(&env, &w, "alpha", "check the backup").await;
    let upd = format!("/api/agent/items/{id}/update");
    let (_, v) = call(&env, &w, "POST", &upd, Some(json!({"text": "check the backup twice"}))).await;
    let a = v["id"].as_i64().unwrap_or_else(|| panic!("{v}"));
    assert_eq!(writes(&env).await[0]["applied_id"].as_i64(), Some(a));
    let (_, v) = call(&env, &w, "POST", &upd, Some(json!({"topic": "beta"}))).await;
    let b = v["id"].as_i64().unwrap();
    assert_ne!(a, b);
    let (_, v) = call(&env, &w, "POST", &upd, Some(json!({"topic": "beta"}))).await;
    assert!(v["id"].is_null() && v["changed"] == false, "{v}");
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!(s, 409);
    assert!(v.to_string().contains(&b.to_string()), "{v}");
    let (s, v) = undo(&env, &w, b, true).await;
    assert_eq!((s, v["changes"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
    assert!(v["changes"][0].as_str().unwrap().contains("alpha"), "{v}");
    let (s, v) = undo(&env, &w, b, false).await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!(s, 200, "{v}");
    let row = nier::db::items::get(&env.state.pool, id).await.unwrap().unwrap();
    assert_eq!((row.text.as_str(), row.short.as_str()), ("check the backup", "check the backup"));
    assert_eq!(row.topic_id, Some(topic_id(&env, "alpha").await));
    let (_, v) = call(&env, &w, "POST", &upd, Some(json!({"text": "other"}))).await;
    let c = v["id"].as_i64().unwrap();
    call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({}))).await;
    let (s, v) = undo(&env, &w, c, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("changed since") || v.to_string().contains("stands"), "{v}");
}

async fn topic_id(env: &common::Env, name: &str) -> i64 {
    let (_, v) = env.call("GET", "/api/topics", None).await;
    v.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["id"].as_i64().unwrap()
}

#[tokio::test]
async fn item_update_undo_puts_a_missing_topic_back_to_null() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let t = topic(&env, "alpha", "task").await;
    let n = nier::db::items::NewItem { kind: "later".into(), text: "loose".into(), short: "loose".into(), topic_id: None, ..Default::default() };
    let view = nier::services::items::create(&env.state, n).await.unwrap();
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{}/update", view.id), Some(json!({"topic": "alpha"}))).await;
    assert_eq!(s, 200, "{v}");
    let a = v["id"].as_i64().unwrap();
    assert_eq!(nier::db::items::get(&env.state.pool, view.id).await.unwrap().unwrap().topic_id, Some(t));
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(nier::db::items::get(&env.state.pool, view.id).await.unwrap().unwrap().topic_id, None);
}

#[tokio::test]
async fn items_add_answers_an_undoable_id_that_withdraws_the_item() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    let body = json!({"topic": "alpha", "kind": "later", "text": "check the backup", "owner": "person"});
    let (s, v) = call(&env, &w, "POST", "/api/agent/items", Some(body.clone())).await;
    let a = v["id"].as_i64().unwrap_or_else(|| panic!("{v}"));
    let id = v["item"]["id"].as_i64().unwrap();
    assert_eq!((s, v["changed"].as_bool()), (200, Some(true)));
    assert_eq!(writes(&env).await[0]["applied_id"].as_i64(), Some(a));
    let (_, list) = call(&env, &w, "GET", "/api/agent/sort/applied", None).await;
    assert_eq!((list[0]["action"].as_str(), list[0]["target"].as_str()), (Some("item_add"), Some(id.to_string().as_str())), "{list}");
    let (_, v) = call(&env, &w, "POST", "/api/agent/items", Some(body.clone())).await;
    assert!(v["id"].is_null() && v["changed"] == false, "{v}");
    let (s, v) = undo(&env, &w, a, true).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["changes"][0].as_str().unwrap().starts_with("withdraw item"), "{v}");
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!(s, 200, "{v}");
    let row = nier::db::items::get(&env.state.pool, id).await.unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.closed_by.as_deref()), ("dismissed", Some("agent")));
    let (_, open) = call(&env, &w, "GET", "/api/agent/items?limit=100", None).await;
    assert!(open.as_array().unwrap().iter().all(|i| i["id"].as_i64() != Some(id)), "{open}");
    let (_, v) = call(&env, &w, "POST", "/api/agent/items", Some(body.clone())).await;
    assert!(v["changed"] == true && v["item"]["id"].as_i64() != Some(id), "{v}");
    let id2 = v["item"]["id"].as_i64().unwrap();
    let a2 = v["id"].as_i64().unwrap();
    call(&env, &w, "POST", &format!("/api/agent/items/{id2}/close"), Some(json!({}))).await;
    let (s, v) = undo(&env, &w, a2, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("stands"), "{v}");
    let (_, v) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": "alpha", "kind": "later", "text": "third", "owner": "person"}))).await;
    let (id3, a3) = (v["item"]["id"].as_i64().unwrap(), v["id"].as_i64().unwrap());
    nier::db::items::dismiss(&env.state.pool, id3, nier::db::items::By::Person, 5).await.unwrap();
    let (s, v) = undo(&env, &w, a3, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("changed since"), "{v}");
}

#[tokio::test]
async fn items_update_changes_text_and_topic_of_open_items_only() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    let (_, v) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": "alpha", "kind": "later", "text": "old words", "owner": "person"}))).await;
    let id = v["item"]["id"].as_i64().unwrap();
    let url = format!("/api/agent/items/{id}/update");
    let (s, v) = call(&env, &w, "POST", &url, Some(json!({"text": "new words\nsecond line"}))).await;
    assert_eq!((s, v["changed"].as_bool(), v["item"]["text"].as_str(), v["item"]["short"].as_str(), v["item"]["topic_id"].as_i64()), (200, Some(true), Some("new words\nsecond line"), Some("new words"), Some(a)), "{v}");
    let (s, v) = call(&env, &w, "POST", &url, Some(json!({"topic": "beta"}))).await;
    assert_eq!((s, v["item"]["topic_id"].as_i64(), v["item"]["short"].as_str()), (200, Some(b), Some("new words")));
    let (_, v) = call(&env, &w, "POST", &url, Some(json!({"topic": a.to_string(), "text": "third"}))).await;
    assert_eq!((v["item"]["topic_id"].as_i64(), v["item"]["text"].as_str()), (Some(a), Some("third")));
    let (_, v) = call(&env, &w, "POST", &url, Some(json!({"text": "third"}))).await;
    assert_eq!(v["changed"], false);
    let (s, _) = call(&env, &w, "POST", &url, Some(json!({"text": "x", "dry_run": true}))).await;
    assert_eq!(s, 200);
    let (_, v) = call(&env, &w, "GET", "/api/agent/items?topic=alpha", None).await;
    assert_eq!(v[0]["text"], "third");
    assert_eq!(call(&env, &w, "POST", &url, Some(json!({}))).await.0, 400);
    assert_eq!(call(&env, &w, "POST", &url, Some(json!({"text": " "}))).await.0, 400);
    assert_eq!(call(&env, &w, "POST", &url, Some(json!({"topic": "nope"}))).await.0, 404);
    assert_eq!(call(&env, &w, "POST", "/api/agent/items/999/update", Some(json!({"text": "x"}))).await.0, 404);
    call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({}))).await;
    let (s, _) = call(&env, &w, "POST", &url, Some(json!({"text": "after close"}))).await;
    assert_eq!(s, 409);
    let (_, v) = call(&env, &w, "GET", "/api/agent/items?state=closed", None).await;
    assert_eq!(v[0]["text"], "third");
}

#[tokio::test]
async fn topics_create_is_idempotent_and_lists_filter() {
    let env = common::env().await;
    let (w, r) = keys(&env).await;
    let (_, v) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "ciel-fixes", "kind": "task", "state": "paused"}))).await;
    assert_eq!((v["changed"].as_bool(), v["topic"]["state"].as_str()), (Some(true), Some("paused")));
    let (_, again) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "ciel-fixes", "kind": "area"}))).await;
    assert_eq!((again["changed"].as_bool(), again["topic"]["kind"].as_str()), (Some(false), Some("task")));
    assert_eq!(call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "x", "kind": "weird"}))).await.0, 400);
    assert_eq!(call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "x", "kind": "task", "bogus": "g"}))).await.0, 400);
    topic(&env, "dotfiles", "area").await;
    let (_, by_q) = call(&env, &r, "GET", "/api/agent/topics?q=dot", None).await;
    assert_eq!(by_q.as_array().unwrap().len(), 1);
    let (_, by_state) = call(&env, &r, "GET", "/api/agent/topics?state=paused", None).await;
    assert_eq!(by_state[0]["name"], "ciel-fixes");
    let (_, limited) = call(&env, &r, "GET", "/api/agent/topics?limit=1", None).await;
    assert_eq!(limited.as_array().unwrap().len(), 1);
    let (s, one) = call(&env, &r, "GET", "/api/agent/topics/dotfiles", None).await;
    assert_eq!((s, one["threads"].as_array().unwrap().len()), (200, 1));
}

#[tokio::test]
async fn uc_agent_5_an_ambiguous_name_answers_409_with_candidates() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "dotfiles", "area").await;
    topic(&env, "dotfiles-old", "task").await;
    let (s, v) = call(&env, &w, "GET", "/api/agent/topics/dot", None).await;
    assert_eq!(s, 409);
    assert_eq!(v["candidates"].as_array().unwrap().len(), 2);
    assert!(v["hint"].as_str().unwrap().contains("candidate"));
    let (s, v) = call(&env, &w, "POST", "/api/agent/topics/dot/archive", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 409, "{v}");
    let (_, t) = call(&env, &w, "GET", "/api/agent/topics/dotfiles", None).await;
    assert_eq!(t["state"], "active");
    assert_eq!(call(&env, &w, "GET", "/api/agent/topics/zzz", None).await.0, 404);
    let (s, _) = call(&env, &w, "POST", "/api/agent/topics/dotfiles/merge", Some(json!({"into": "dot"}))).await;
    assert_eq!(s, 409);
    let log = writes(&env).await;
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["status"], 409);
}

#[tokio::test]
async fn general_reference_resolves_to_the_general_topic() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let before = call(&env, &w, "GET", "/api/agent/topics", None).await.1.as_array().unwrap().len();
    assert_eq!(call(&env, &w, "POST", "/api/agent/items", Some(json!({"text": "x", "kind": "later", "owner": "person", "topic": "General", "dry_run": true}))).await.0, 404);
    assert_eq!(call(&env, &w, "GET", "/api/agent/topics/general", None).await.0, 404);
    assert_eq!(call(&env, &w, "GET", "/api/agent/topics", None).await.1.as_array().unwrap().len(), before);
    let id = nier::services::topics::general(&env.state).await.unwrap().id;
    nier::db::topics::rename(&env.state.pool, id, "Inbox", nier::db::now_ms()).await.unwrap();
    topic(&env, "general-notes", "task").await;
    for r in ["General", "general"] {
        let (s, v) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"text": format!("a {r}"), "kind": "later", "owner": "person", "topic": r, "dry_run": true}))).await;
        assert_eq!((s, v["plan"].as_array().unwrap().len()), (200, 1), "{v}");
        let (s, v) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"text": format!("b {r}"), "kind": "later", "owner": "person", "topic": r, "dry_run": false}))).await;
        assert_eq!((s, v["item"]["topic_id"].as_i64()), (200, Some(id)), "{v}");
    }
    let (s, v) = call(&env, &w, "GET", "/api/agent/topics/general", None).await;
    assert_eq!((s, v["id"].as_i64()), (200, Some(id)), "{v}");
    assert_eq!(call(&env, &w, "GET", "/api/agent/items?topic=GENERAL", None).await.0, 200);
    let named = topic(&env, "General", "task").await;
    let (s, v) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"text": "c", "kind": "later", "owner": "person", "topic": "General", "dry_run": false}))).await;
    assert_eq!((s, v["item"]["topic_id"].as_i64()), (200, Some(named)), "{v}");
}

#[tokio::test]
async fn general_reference_falls_back_to_the_only_chat_topic() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    assert_eq!(call(&env, &w, "GET", "/api/agent/topics/general", None).await.0, 404);
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let chat = nier::db::topics::chat_topic(&env.state.pool).await.unwrap().unwrap().id;
    for r in ["General", "general"] {
        let (s, v) = call(&env, &w, "GET", &format!("/api/agent/topics/{r}"), None).await;
        assert_eq!((s, v["id"].as_i64()), (200, Some(chat)), "{v}");
    }
    let id = nier::services::topics::general(&env.state).await.unwrap().id;
    let (s, v) = call(&env, &w, "GET", "/api/agent/topics/general", None).await;
    assert_eq!((s, v["id"].as_i64()), (200, Some(id)), "{v}");
}

#[tokio::test]
async fn uc_agent_6_the_spec_route_equals_the_generated_spec() {
    let env = common::env().await;
    let (_, r) = keys(&env).await;
    let (s, v) = call(&env, &r, "GET", "/api/agent", None).await;
    assert_eq!(s, 200);
    assert_eq!(v, nier::services::agent_spec::spec_value());
    let names: Vec<&str> = v["workflows"].as_array().unwrap().iter().map(|w| w["id"].as_str().unwrap()).collect();
    assert!(names.contains(&"auto-sort") && names.contains(&"undo"));
    assert_eq!(v["app"], "nier");
    assert!(v["routes"].as_array().unwrap().iter().any(|r| r["id"] == "threads.engine"));
    let merge = v["routes"].as_array().unwrap().iter().find(|r| r["id"] == "topics.merge").unwrap();
    assert!(merge["destructive"].as_bool().unwrap());
    assert_eq!(env.call("GET", "/api/agent", None).await.0, 401);
}

#[tokio::test]
async fn uc_agent_7_cli_writes_a_0600_file_refuses_overwrite_and_stores_only_the_hash() {
    let env = common::env().await;
    let file = env.dir.path().join("cfg/agent-key");
    let written = agent_key::create(&env.state.pool, "phase-b", "write", &file, false).await.unwrap();
    assert_eq!(written, file);
    #[cfg(unix)]
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    #[cfg(windows)]
    assert!(nier::platform::files::is_private(&file).unwrap());
    let token = std::fs::read_to_string(&file).unwrap();
    assert_eq!(token.len(), 64);
    let err = agent_key::create(&env.state.pool, "second", "read", &file, false).await.unwrap_err();
    assert!(err.to_string().contains("--force"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), token);
    assert!(agent_keys::list(&env.state.pool).await.unwrap().iter().all(|k| k.name != "second"));
    let rows = agent_keys::list(&env.state.pool).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].hash, token);
    assert_eq!(call(&env, &token, "POST", "/api/agent/topics", Some(json!({"name": "viakey", "kind": "task"}))).await.0, 200);
    agent_key::create(&env.state.pool, "second", "read", &file, true).await.unwrap();
    assert_ne!(std::fs::read_to_string(&file).unwrap(), token);
    #[cfg(unix)]
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    #[cfg(windows)]
    assert!(nier::platform::files::is_private(&file).unwrap());
    let lines = agent_key::list_lines(&env.state.pool).await.unwrap();
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| !l.contains(&token)));
    agent_keys::revoke(&env.state.pool, "phase-b").await.unwrap();
    assert_eq!(call(&env, &token, "GET", "/api/agent/topics", None).await.0, 401);
    assert!(agent_key::create(&env.state.pool, "second", "read", &env.dir.path().join("other"), false).await.is_err());
    assert!(!env.dir.path().join("other").exists());
}

async fn press(env: &common::Env, thread: i64, folder: &str, action: &str, target: Option<&str>) {
    let mut worker = None;
    for _ in 0..400 {
        worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap();
        if worker.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let worker = worker.expect("the run's worker never started");
    let mut data = json!({"folder": folder, "action": action});
    if let Some(t) = target {
        data["target"] = json!(t);
    }
    buttons::press(&env.state, &worker, "propose-sort", "because", Some(data)).await.unwrap();
}

#[tokio::test]
async fn sort_runs_proposals_accept_and_refuse_through_the_agent_routes() {
    let env = common::env().await;
    let (w, r) = keys(&env).await;
    topic(&env, "dotfiles", "area").await;
    topic(&env, "kitty", "task").await;
    topic(&env, "old-stuff", "task").await;
    let (s, run) = call(&env, &w, "POST", "/api/agent/sort/propose", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{run}");
    assert!(run["hint"].as_str().unwrap().contains("poll"));
    assert_eq!(call(&env, &w, "POST", "/api/agent/sort/propose", Some(json!({"dry_run": false}))).await.0, 409);
    let (_, runs) = call(&env, &r, "GET", "/api/agent/sort/runs", None).await;
    assert_eq!(runs[0]["state"], "running");
    let scratch = run["run"]["topic_id"].as_i64().unwrap();
    let (_, st) = call(&env, &r, "GET", &format!("/api/agent/topics/{scratch}"), None).await;
    let thread = st["threads"][0]["id"].as_i64().unwrap();
    press(&env, thread, "kitty", "thread_of", Some("dotfiles")).await;
    press(&env, thread, "old-stuff", "archive", None).await;
    let (_, pending) = call(&env, &r, "GET", "/api/agent/sort/proposals?state=pending", None).await;
    assert_eq!(pending.as_array().unwrap().len(), 2);
    let run_id = runs[0]["id"].as_i64().unwrap();
    let (_, by_run) = call(&env, &r, "GET", &format!("/api/agent/sort/proposals?run={}", run_id + 100), None).await;
    assert!(by_run.as_array().unwrap().is_empty());
    let kitty = pending.as_array().unwrap().iter().find(|p| p["topic"] == "kitty").unwrap()["id"].as_i64().unwrap();
    let old = pending.as_array().unwrap().iter().find(|p| p["topic"] == "old-stuff").unwrap()["id"].as_i64().unwrap();

    let (s, plan) = call(&env, &w, "POST", &format!("/api/agent/sort/proposals/{kitty}/accept"), Some(json!({}))).await;
    assert_eq!((s, plan["dry_run"].as_bool(), plan["state"].as_str()), (200, Some(true), Some("pending")), "{plan}");
    assert!(plan["change"]["plan"][0].as_str().unwrap().contains("dotfiles"));
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/sort/proposals/{kitty}/accept"), Some(json!({"dry_run": false, "action": "archive"}))).await;
    assert_eq!((s, v["state"].as_str(), v["change"]["action"].as_str()), (200, Some("accepted"), Some("archive")), "{v}");
    assert_eq!(call(&env, &w, "POST", &format!("/api/agent/sort/proposals/{kitty}/accept"), Some(json!({"dry_run": false}))).await.0, 409);
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/sort/proposals/{old}/refuse"), Some(json!({"reason": "still used"}))).await;
    assert_eq!((s, v["state"].as_str(), v["applied_note"].as_str()), (200, Some("refused"), Some("still used")));
    assert_eq!(call(&env, &w, "POST", "/api/agent/sort/proposals/999/refuse", Some(json!({}))).await.0, 404);
    let (_, applied) = call(&env, &r, "GET", "/api/agent/sort/applied", None).await;
    assert_eq!((applied[0]["actor"].as_str(), applied[0]["action"].as_str(), applied[0]["proposal_id"].as_i64()), (Some("agent:writer"), Some("archive"), Some(kitty)));
    let log = writes(&env).await;
    assert!(log.iter().any(|l| l["route"] == "POST /api/agent/sort/proposals/{id}/accept" && l["applied_id"].is_number()));
}

#[tokio::test]
async fn a_server_fault_on_an_agent_route_is_reported_as_a_bug_with_a_generic_error() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    sqlx::query("DROP TABLE agent_writes").execute(&env.state.pool).await.unwrap();
    let (s, v) = call(&env, &w, "GET", "/api/agent/writes", None).await;
    assert_eq!(s, 500);
    assert_eq!(v["error"], "internal error");
    assert!(v["hint"].is_string());
    assert_eq!(env.sink.count_of(BugKind::AgentRouteFailed), 1);
}

#[tokio::test]
async fn non_destructive_writes_accept_dry_run_and_change_nothing_when_true() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    let (_, v) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": "alpha", "kind": "later", "text": "x", "dry_run": true, "owner": "person"}))).await;
    assert_eq!((v["changed"].as_bool(), v["dry_run"].as_bool()), (Some(false), Some(true)), "{v}");
    assert!(v["plan"].as_array().is_some_and(|p| p.len() == 1));
    let (_, v) = call(&env, &w, "GET", "/api/agent/items", None).await;
    assert!(v.as_array().unwrap().is_empty());
    let (_, v) = call(&env, &w, "POST", "/api/agent/items", Some(json!({"topic": "alpha", "kind": "later", "text": "x", "dry_run": false, "owner": "person"}))).await;
    let id = v["item"]["id"].as_i64().unwrap();
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({"dry_run": true}))).await;
    assert_eq!((s, v["changed"].as_bool()), (200, Some(false)));
    let (_, v) = call(&env, &w, "GET", "/api/agent/items?state=closed", None).await;
    assert!(v.as_array().unwrap().is_empty());
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({"dry_run": false}))).await;
    assert_eq!(v["item"]["state"], "closed");
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/reopen"), Some(json!({"dry_run": true}))).await;
    assert_eq!(v["changed"], false);
    let (_, v) = call(&env, &w, "GET", "/api/agent/items?state=open", None).await;
    assert!(v.as_array().unwrap().is_empty());
    let (_, v) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "beta", "kind": "task", "dry_run": true}))).await;
    assert_eq!(v["changed"], false);
    let (_, v) = call(&env, &w, "GET", "/api/agent/topics?q=beta", None).await;
    assert!(v.as_array().unwrap().is_empty());
    let (s, v) = call(&env, &w, "POST", "/api/agent/topics/alpha/info", Some(json!({"goal": "g", "dry_run": true}))).await;
    assert_eq!((s, v["changed"].as_bool()), (200, Some(false)));
    let (_, v) = call(&env, &w, "GET", "/api/agent/topics/alpha", None).await;
    assert!(v["goal"].is_null() || v["goal"] == "");
    let (s, _) = call(&env, &w, "POST", "/api/agent/sort/proposals/1/refuse", Some(json!({"dry_run": true}))).await;
    assert_eq!(s, 404);
    let n = writes(&env).await.len();
    assert_eq!(n, 2);
}

#[tokio::test]
async fn topic_create_and_refuse_dry_runs_answer_like_the_real_call() {
    let env = common::env().await;
    let (w, r) = keys(&env).await;
    let id = topic(&env, "kitty", "task").await;
    topic(&env, "old-stuff", "task").await;
    for body in [json!({"name": "beta", "kind": "weird"}), json!({"name": " ", "kind": "task"}), json!({"name": "beta", "kind": "task", "state": "done"}), json!({"name": "beta", "kind": "task", "goal": "a\nb"})] {
        let mut dry = body.clone();
        dry["dry_run"] = json!(true);
        assert_eq!(call(&env, &w, "POST", "/api/agent/topics", Some(dry)).await.0, 400, "{body}");
    }
    let (s, v) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "kitty", "kind": "task", "dry_run": true}))).await;
    assert_eq!((s, v["changed"].as_bool(), v["dry_run"].as_bool()), (200, Some(false), Some(true)), "{v}");
    assert!(v.get("plan").is_none_or(|p| p.as_array().unwrap().is_empty()));
    assert!(v["hint"].as_str().unwrap().contains(&id.to_string()), "{v}");
    let (s, v) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "beta", "kind": "task", "state": "paused", "goal": "g", "dry_run": true}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["plan"].as_array().unwrap().len(), 1, "{v}");
    assert!(v.get("topic").is_none(), "{v}");
    let (_, v) = call(&env, &r, "GET", "/api/agent/topics?q=beta", None).await;
    assert!(v.as_array().unwrap().is_empty());
    assert_eq!(call(&env, &w, "POST", "/api/agent/sort/proposals/999/refuse", Some(json!({"dry_run": true}))).await.0, 404);
    let (_, run) = call(&env, &w, "POST", "/api/agent/sort/propose", Some(json!({"dry_run": false}))).await;
    let (_, st) = call(&env, &r, "GET", &format!("/api/agent/topics/{}", run["run"]["topic_id"].as_i64().unwrap()), None).await;
    let thread = st["threads"][0]["id"].as_i64().unwrap();
    press(&env, thread, "kitty", "archive", None).await;
    let (_, pending) = call(&env, &r, "GET", "/api/agent/sort/proposals?state=pending", None).await;
    let p = pending[0]["id"].as_i64().unwrap();
    let path = format!("/api/agent/sort/proposals/{p}/refuse");
    let (s, v) = call(&env, &w, "POST", &path, Some(json!({"dry_run": true}))).await;
    assert_eq!((s, v["changed"].as_bool(), v["proposal"]["state"].as_str()), (200, Some(false), Some("pending")), "{v}");
    assert_eq!(v["plan"].as_array().unwrap().len(), 1);
    assert_eq!(call(&env, &w, "POST", &path, Some(json!({"dry_run": false}))).await.0, 200);
    assert_eq!(call(&env, &w, "POST", &path, Some(json!({"dry_run": true}))).await.0, 409);
    assert_eq!(writes(&env).await.len(), 2);
}

#[tokio::test]
async fn topic_info_dry_run_runs_the_real_checks() {
    let env = common::env().await;
    let (w, r) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    let path = "/api/agent/topics/alpha/info";
    for body in [json!({"goal": "a\nb"}), json!({"doc_page": "nowhere/x.md"}), json!({"notes": "x".repeat(21000)})] {
        let mut dry = body.clone();
        dry["dry_run"] = json!(true);
        assert_eq!(call(&env, &w, "POST", path, Some(dry)).await.0, 400);
        assert_eq!(call(&env, &w, "POST", path, Some(body)).await.0, 400);
    }
    assert_eq!(call(&env, &w, "POST", "/api/agent/topics/nope/info", Some(json!({"goal": "g", "dry_run": true}))).await.0, 404);
    let (s, v) = call(&env, &w, "POST", path, Some(json!({"goal": "g", "dry_run": true}))).await;
    assert_eq!((s, v["changed"].as_bool(), v["plan"].as_array().map(Vec::len)), (200, Some(false), Some(1)), "{v}");
    let (_, v) = call(&env, &r, "GET", "/api/agent/topics/alpha", None).await;
    assert!(v["goal"].is_null() || v["goal"] == "");
    assert_eq!(call(&env, &w, "POST", path, Some(json!({"goal": "g", "dry_run": false}))).await.0, 200);
    let (_, v) = call(&env, &w, "POST", path, Some(json!({"goal": "g", "dry_run": true}))).await;
    assert!(v.get("plan").is_none_or(|p| p.as_array().unwrap().is_empty()), "{v}");
    assert!(v["hint"].as_str().unwrap().contains("nothing to do"));
}

#[tokio::test]
async fn each_worker_gets_its_own_write_key_whose_writes_are_logged_and_which_dies_with_it() {
    let env = common::env().await;
    let t = env.new_thread("alpha").await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(s, 200);
    env.wait_sent("nier-1", 1).await;
    let spec = env.engine.spec("nier-1").unwrap();
    let key = spec.env.iter().find(|(k, _)| k == "NIER_AGENT_KEY").map(|(_, v)| v.clone()).expect("NIER_AGENT_KEY in the worker env");
    let a = env.call("GET", "/api/topics", None).await.1[0]["id"].as_i64().unwrap();
    let (s, v) = call(&env, &key, "POST", &format!("/api/agent/topics/{a}/rename"), Some(json!({"name": "renamed", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let applied = v["id"].as_i64().unwrap();
    assert_eq!(writes(&env).await[0]["key_name"], "worker-1");
    let (_, applied_list) = call(&env, &key, "GET", "/api/agent/sort/applied", None).await;
    assert_eq!(applied_list[0]["actor"], "agent:worker-1");
    let (s, _) = call(&env, &key, "POST", &format!("/api/agent/undo/{applied}"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200);
    env.engine.die("nier-1");
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms()).await;
    let (s, _) = call(&env, &key, "GET", "/api/agent/topics", None).await;
    assert_eq!(s, 401);
    assert!(agent_keys::list(&env.state.pool).await.unwrap().iter().all(|k| k.revoked.is_some()));
}

#[tokio::test]
async fn the_sweep_revokes_a_worker_key_whose_worker_is_no_longer_live() {
    let env = common::env().await;
    let t = env.new_thread("alpha").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_sent("nier-1", 1).await;
    let key = env.engine.spec("nier-1").unwrap().env.into_iter().find(|(k, _)| k == "NIER_AGENT_KEY").unwrap().1;
    let orphan = sqlx::query("INSERT INTO agent_keys (name, hash, scope, created) VALUES ('worker-99', 'h', 'write', 1)").execute(&env.state.pool).await.unwrap().last_insert_rowid();
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms()).await;
    let (s, _) = call(&env, &key, "GET", "/api/agent/topics", None).await;
    assert_eq!(s, 200, "the live worker keeps its key");
    let revoked: Option<i64> = sqlx::query_scalar("SELECT revoked FROM agent_keys WHERE id = ?").bind(orphan).fetch_one(&env.state.pool).await.unwrap();
    assert!(revoked.is_some());
    workers_q::set_state(&env.state.pool, 1, "dead").await.unwrap();
    nier::services::workers::sweep_once(&env.state, nier::db::now_ms()).await;
    let (s, _) = call(&env, &key, "GET", "/api/agent/topics", None).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn an_agent_renames_a_thread_and_moves_a_topic_under_an_area_with_a_thread_name() {
    let env = common::env().await;
    let (w, r) = keys(&env).await;
    let area = topic(&env, "radis", "area").await;
    let b = topic(&env, "radis-login", "task").await;
    let (_, t) = env.call("GET", "/api/topics", None).await;
    let thread = t.as_array().unwrap().iter().find(|x| x["id"] == area).unwrap()["threads"][0]["id"].as_i64().unwrap();
    let path = format!("/api/agent/threads/{thread}/rename");
    let (s, v) = call(&env, &w, "POST", &path, Some(json!({"title": "main"}))).await;
    assert_eq!((s, v["dry_run"].as_bool(), v["changed"].as_bool()), (200, Some(true), Some(true)), "{v}");
    assert!(writes(&env).await.is_empty());
    assert_eq!(call(&env, &r, "POST", &path, Some(json!({"title": "main", "dry_run": false}))).await.0, 403);
    let (s, v) = call(&env, &w, "POST", &path, Some(json!({"title": "main", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let applied = v["id"].as_i64().unwrap();
    let log = writes(&env).await;
    assert_eq!((log[0]["route"].as_str(), log[0]["applied_id"].as_i64()), (Some("POST /api/agent/threads/{id}/rename"), Some(applied)));
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/topics/{b}/move"), Some(json!({"area": "radis", "thread_name": "login", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let (_, t) = env.call("GET", "/api/topics", None).await;
    let titles: Vec<&str> = t.as_array().unwrap().iter().find(|x| x["id"] == area).unwrap()["threads"].as_array().unwrap().iter().map(|x| x["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["main", "login"]);
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/undo/{applied}"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 409, "a later move into the same area stands: {v}");
    assert_eq!(call(&env, &w, "POST", "/api/agent/threads/999/rename", Some(json!({"title": "x", "dry_run": false}))).await.0, 404);
}

#[tokio::test]
async fn an_agent_archives_and_unarchives_a_thread_with_dry_run_log_and_undo() {
    let env = common::env().await;
    let (w, r) = keys(&env).await;
    let area = topic(&env, "vertige", "area").await;
    nier::services::topics::create(&env.state, "old", nier::services::topics::TopicKind::Area, Some(area)).await.unwrap();
    let threads = |v: &Value| v["threads"].as_array().unwrap().iter().map(|t| (t["title"].as_str().unwrap().to_string(), t["archived"].as_bool().unwrap())).collect::<Vec<_>>();
    let (_, v) = call(&env, &w, "GET", "/api/agent/topics/vertige", None).await;
    let old = v["threads"].as_array().unwrap().iter().find(|t| t["title"] == "old").unwrap()["id"].as_i64().unwrap();
    let path = format!("/api/agent/threads/{old}/archive");
    let (s, v) = call(&env, &w, "POST", &path, Some(json!({}))).await;
    assert_eq!((s, v["dry_run"].as_bool(), v["changed"].as_bool()), (200, Some(true), Some(true)), "{v}");
    assert!(writes(&env).await.is_empty());
    assert_eq!(call(&env, &r, "POST", &path, Some(json!({"dry_run": false}))).await.0, 403);
    let (s, v) = call(&env, &w, "POST", &path, Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let applied = v["id"].as_i64().unwrap();
    let log = writes(&env).await;
    assert_eq!((log[0]["route"].as_str(), log[0]["applied_id"].as_i64()), (Some("POST /api/agent/threads/{id}/archive"), Some(applied)));
    let (_, v) = call(&env, &w, "GET", "/api/agent/topics/vertige", None).await;
    assert_eq!(threads(&v), [("vertige".to_string(), false), ("old".to_string(), true)]);
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/threads/{old}/unarchive"), Some(json!({"dry_run": false}))).await;
    assert_eq!((s, v["action"].as_str()), (200, Some("unarchive_thread")), "{v}");
    let (s, v) = call(&env, &w, "POST", &format!("/api/agent/undo/{}", v["id"].as_i64().unwrap()), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let (_, v) = call(&env, &w, "GET", "/api/agent/topics/vertige", None).await;
    assert_eq!(threads(&v), [("vertige".to_string(), false), ("old".to_string(), true)]);
    assert_eq!(call(&env, &w, "POST", "/api/agent/threads/999/archive", Some(json!({"dry_run": false}))).await.0, 404);
}

async fn guarded_env() -> common::Env {
    common::env_with(|c| c.agy_guard = Some("g".into())).await
}

async fn engine_fixture(env: &common::Env) -> (String, i64, i64, i64) {
    let area = topic(env, "home", "area").await;
    nier::services::topics::create(&env.state, "spare", nier::services::topics::TopicKind::Area, Some(area)).await.unwrap();
    let (_, v) = env.call("GET", "/api/topics", None).await;
    let threads = v.as_array().unwrap().iter().find(|t| t["id"] == area).unwrap()["threads"].as_array().unwrap().clone();
    let (own, scratch) = (threads[0]["id"].as_i64().unwrap(), threads[1]["id"].as_i64().unwrap());
    env.call("POST", &format!("/api/threads/{own}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_sent("nier-1", 1).await;
    let key = env.engine.spec("nier-1").unwrap().env.into_iter().find(|(k, _)| k == "NIER_AGENT_KEY").unwrap().1;
    (key, own, scratch, area)
}

async fn engine_of(env: &common::Env, thread: i64) -> String {
    let (_, v) = env.call("GET", "/api/topics", None).await;
    v.as_array().unwrap().iter().flat_map(|t| t["threads"].as_array().unwrap().clone()).find(|t| t["id"] == thread).unwrap()["engine"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn an_agent_switches_a_scratch_thread_of_its_topic_to_another_engine() {
    let env = guarded_env().await;
    let (key, _own, scratch, _) = engine_fixture(&env).await;
    let path = format!("/api/agent/threads/{scratch}/engine");
    let (s, v) = call(&env, &key, "POST", &path, Some(json!({"engine": "agy", "dry_run": true}))).await;
    assert_eq!((s, v["changed"].as_bool(), v["dry_run"].as_bool()), (200, Some(false), Some(true)), "{v}");
    assert!(!v["plan"].as_array().unwrap().is_empty());
    assert_eq!(engine_of(&env, scratch).await, "claude-code");
    assert!(writes(&env).await.is_empty());
    let (s, v) = call(&env, &key, "POST", &path, Some(json!({"engine": "agy"}))).await;
    assert_eq!((s, v["engine"].as_str(), v["applies"].as_str(), v["auto"].as_bool(), v["changed"].as_bool()), (200, Some("agy"), Some("next_start"), Some(true), Some(true)), "{v}");
    assert_eq!(engine_of(&env, scratch).await, "agy");
    let markers = || async { env.events(scratch).await.into_iter().filter(|e| e["kind"] == "marker" && e["body"]["kind"] == "engine").collect::<Vec<_>>() };
    let m = markers().await;
    assert_eq!((m.len(), m[0]["body"]["from"].as_str(), m[0]["body"]["to"].as_str()), (1, Some("claude-code"), Some("agy")));
    let log = writes(&env).await;
    assert_eq!((log.len(), log[0]["key_name"].as_str()), (1, Some("worker-1")), "{log:?}");
    let (s, v) = call(&env, &key, "POST", &path, Some(json!({"engine": "agy"}))).await;
    assert_eq!((s, v["changed"].as_bool()), (200, Some(false)), "{v}");
    assert_eq!(markers().await.len(), 1);
}

#[tokio::test]
async fn the_engine_route_refuses_the_callers_own_thread_other_topics_and_non_worker_keys() {
    let env = guarded_env().await;
    let (key, own, scratch, _) = engine_fixture(&env).await;
    let (w, r) = keys(&env).await;
    let other = env.new_thread("elsewhere").await;
    let route = |t: i64| format!("/api/agent/threads/{t}/engine");
    let (s, v) = call(&env, &key, "POST", &route(own), Some(json!({"engine": "agy"}))).await;
    assert_eq!(s, 400, "{v}");
    assert!(v["error"].as_str().unwrap().contains("your own thread"), "{v}");
    assert_eq!(engine_of(&env, own).await, "claude-code");
    assert_eq!(call(&env, &key, "POST", &route(other), Some(json!({"engine": "agy"}))).await.0, 403);
    assert_eq!(call(&env, &w, "POST", &route(scratch), Some(json!({"engine": "agy"}))).await.0, 403);
    assert_eq!(call(&env, &r, "POST", &route(scratch), Some(json!({"engine": "agy"}))).await.0, 403);
    assert_eq!(call(&env, &key, "POST", &route(scratch), Some(json!({"engine": "gemini"}))).await.0, 400);
    assert_eq!(call(&env, &key, "POST", &route(999), Some(json!({"engine": "agy"}))).await.0, 404);
    assert_eq!(call(&env, &key, "POST", &route(scratch), Some(json!({"engine": "agy", "effort": "bogus"}))).await.0, 400);
    assert_eq!(engine_of(&env, scratch).await, "claude-code");
    assert_eq!(call(&env, &key, "POST", &route(scratch), Some(json!({"engine": "agy", "color": "red"}))).await.0, 400);
}

#[tokio::test]
async fn the_engine_route_only_switches_to_engines_that_check_commands() {
    let env = common::env().await;
    let (key, _own, scratch, _) = engine_fixture(&env).await;
    let path = format!("/api/agent/threads/{scratch}/engine");
    for engine in ["codex", "pi", "agy"] {
        for dry_run in [true, false] {
            let (s, v) = call(&env, &key, "POST", &path, Some(json!({"engine": engine, "dry_run": dry_run}))).await;
            assert_eq!(s, 403, "{engine} {v}");
            assert!(v["error"].as_str().unwrap().contains("runs it without command checks; only the person does that"), "{v}");
        }
    }
    assert_eq!(engine_of(&env, scratch).await, "claude-code");
    let (s, v) = call(&env, &key, "POST", &path, Some(json!({"engine": "claude-code"}))).await;
    assert_eq!((s, v["changed"].as_bool()), (200, Some(false)), "{v}");
    let env = guarded_env().await;
    let (key, _own, scratch, _) = engine_fixture(&env).await;
    let path = format!("/api/agent/threads/{scratch}/engine");
    assert_eq!(call(&env, &key, "POST", &path, Some(json!({"engine": "codex"}))).await.0, 403);
    assert_eq!(call(&env, &key, "POST", &path, Some(json!({"engine": "agy"}))).await.0, 200);
    assert_eq!(engine_of(&env, scratch).await, "agy");
}

#[tokio::test]
async fn an_agent_adds_a_scratch_thread_to_its_own_topic_and_may_use_any_engine_on_it() {
    let env = common::env().await;
    let (key, own, _scratch, area) = engine_fixture(&env).await;
    let (w, _) = keys(&env).await;
    let (s, v) = call(&env, &key, "POST", "/api/agent/threads", Some(json!({"name": "live check (scratch)", "engine": "codex", "dry_run": true}))).await;
    assert_eq!((s, v["changed"].as_bool(), v["thread_id"].is_null()), (200, Some(false), true), "{v}");
    assert!(writes(&env).await.is_empty());
    let (s, v) = call(&env, &key, "POST", "/api/agent/threads", Some(json!({"name": "live check (scratch)", "engine": "codex"}))).await;
    assert_eq!((s, v["engine"].as_str(), v["topic_id"].as_i64()), (200, Some("codex"), Some(area)), "{v}");
    let made = v["thread_id"].as_i64().unwrap();
    assert_eq!(engine_of(&env, made).await, "codex");
    let (s, v) = call(&env, &key, "POST", &format!("/api/agent/threads/{made}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s, v["engine"].as_str()), (200, Some("pi")), "{v}");
    let (s, v) = call(&env, &key, "POST", &format!("/api/agent/threads/{own}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!(s, 400, "{v}");
    assert_eq!(call(&env, &key, "POST", "/api/agent/threads", Some(json!({"name": "live check (scratch)"}))).await.0, 409);
    assert_eq!(call(&env, &key, "POST", "/api/agent/threads", Some(json!({"name": "real thread"}))).await.0, 400);
    assert_eq!(call(&env, &key, "POST", "/api/agent/threads", Some(json!({"name": "x (scratch)", "engine": "gemini"}))).await.0, 400);
    assert_eq!(call(&env, &key, "POST", "/api/agent/threads", Some(json!({"name": "x (scratch)", "topic": 1}))).await.0, 400);
    assert_eq!(call(&env, &w, "POST", "/api/agent/threads", Some(json!({"name": "y (scratch)"}))).await.0, 403);
    let (_, v) = env.call("GET", "/api/topics", None).await;
    let titles: Vec<&str> = v.as_array().unwrap().iter().find(|t| t["id"] == area).unwrap()["threads"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap()).collect();
    assert_eq!(titles.iter().filter(|t| t.ends_with("(scratch)")).count(), 1, "{titles:?}");
}

struct FakePool;

#[async_trait::async_trait]
impl nier::services::usage::JsonApi for FakePool {
    async fn get(&self, path: &str) -> Result<Value, String> {
        const DAY0: i64 = 1_796_169_600_000;
        match path {
            "/api/me/bar" => Ok(json!({"families": {"claude": {"todayPct": 7.7, "cap": null, "accounts": [{"used5h": null, "used7d": 40.0, "serving": true, "onCredits": false, "creditsPct": null, "blocking": [], "size": 1}]}}})),
            "/api/me/usage" => {
                let days: Vec<Value> = (0..7).map(|i| json!({"ts": DAY0 + i * 86_400_000, "accountPct": i as f64, "costEur": i as f64 * 0.5})).collect();
                Ok(json!({"families": {"claude": {"days": days, "pool": {"live": 1, "total": 1, "banked": 0, "onCredits": 0}, "forecast": {"leftAccounts": 3.9, "dryAt": null, "shortfallPct": 0, "holdsWithBanked": false, "nextWeek": null}, "caps": []}}, "sizes": {}}))
            }
            _ => Err(format!("not served: {path}")),
        }
    }
}

#[tokio::test]
async fn an_agent_reads_the_same_usage_and_stats_as_the_person() {
    let mut env = common::env().await;
    env.state.usage = std::sync::Arc::new(nier::services::ccflare::Ccflare::new(std::sync::Arc::new(FakePool)));
    let (w, r) = keys(&env).await;
    for (agent, person) in [("/api/agent/usage", "/api/usage"), ("/api/agent/stats", "/api/stats")] {
        let (ps, pv) = env.call("GET", person, None).await;
        assert_eq!((ps.as_u16(), pv["model"].as_str()), (200, Some("pool")), "{person} {pv}");
        assert_eq!(call(&env, &r, "GET", agent, None).await, (200, pv.clone()), "{agent}");
        assert_eq!(call(&env, &w, "GET", agent, None).await, (200, pv));
        assert_eq!(env.call_with("GET", agent, None, &[]).await.0, 401);
    }
}

#[tokio::test]
async fn an_agent_cannot_turn_a_real_thread_into_a_scratch_one_or_move_unchecked_threads_in() {
    let env = guarded_env().await;
    let (key, _own, spare, _) = engine_fixture(&env).await;
    let rename = |t: i64| format!("/api/agent/threads/{t}/rename");
    let (s, v) = call(&env, &key, "POST", &rename(spare), Some(json!({"title": "spare (scratch)", "dry_run": false}))).await;
    assert_eq!(s, 403, "{v}");
    assert_eq!(call(&env, &key, "POST", &format!("/api/agent/threads/{spare}/engine"), Some(json!({"engine": "codex"}))).await.0, 403);
    let (_, v) = call(&env, &key, "POST", "/api/agent/threads", Some(json!({"name": "t (scratch)", "engine": "codex"}))).await;
    let made = v["thread_id"].as_i64().unwrap();
    assert_eq!(call(&env, &key, "POST", &rename(made), Some(json!({"title": "t", "dry_run": false}))).await.0, 403);
    assert_eq!(call(&env, &key, "POST", &rename(made), Some(json!({"title": "u (scratch)", "dry_run": false}))).await.0, 200);
    assert_eq!(call(&env, &key, "POST", &rename(spare), Some(json!({"title": "other", "dry_run": false}))).await.0, 200);
    let target = topic(&env, "away", "area").await;
    nier::services::topics::create(&env.state, "farther", nier::services::topics::TopicKind::Area, Some(target)).await.unwrap();
    let (_, t) = env.call("GET", "/api/topics", None).await;
    let farther = t.as_array().unwrap().iter().find(|x| x["id"] == target).unwrap()["threads"].as_array().unwrap().iter().find(|x| x["title"] == "farther").unwrap()["id"].as_i64().unwrap();
    let mv = |t: i64| format!("/api/agent/threads/{t}/move");
    sqlx::query("UPDATE threads SET engine = 'codex' WHERE id = ?").bind(farther).execute(&env.state.pool).await.unwrap();
    assert_eq!(call(&env, &key, "POST", &mv(farther), Some(json!({"to": "home", "dry_run": false}))).await.0, 403);
    sqlx::query("UPDATE threads SET engine = 'claude-code', title = 'farther (scratch)' WHERE id = ?").bind(farther).execute(&env.state.pool).await.unwrap();
    assert_eq!(call(&env, &key, "POST", &mv(farther), Some(json!({"to": "home", "dry_run": false}))).await.0, 403);
}

#[tokio::test]
async fn a_busy_scratch_thread_keeps_its_engine() {
    let env = guarded_env().await;
    let (key, _own, scratch, _) = engine_fixture(&env).await;
    env.call("POST", &format!("/api/threads/{scratch}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(scratch, 2).await;
    env.engine.push("nier-2", nier::engine::EngineEventKind::ToolCall { id: "t".into(), name: "Bash".into(), input: json!({}) });
    env.wait_events(scratch, 3).await;
    let path = format!("/api/agent/threads/{scratch}/engine");
    assert_eq!(call(&env, &key, "POST", &path, Some(json!({"engine": "agy"}))).await.0, 409);
    assert_eq!(engine_of(&env, scratch).await, "claude-code");
    env.engine.push("nier-2", nier::engine::EngineEventKind::ToolResult { tool_use_id: "t".into(), content: "x".into(), is_error: false });
    env.engine.push("nier-2", nier::engine::EngineEventKind::AssistantText { text: "ok".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.engine.push("nier-2", nier::engine::EngineEventKind::TurnEnd);
    env.idle(scratch).await;
    let (s, v) = call(&env, &key, "POST", &path, Some(json!({"engine": "agy"}))).await;
    assert_eq!((s, v["applies"].as_str()), (200, Some("now")), "{v}");
    assert_eq!(engine_of(&env, scratch).await, "agy");
}

#[tokio::test]
async fn an_agent_reads_the_live_worker_of_threads_of_its_own_topic() {
    let env = common::env().await;
    let (key, own, scratch, _) = engine_fixture(&env).await;
    let (w, _) = keys(&env).await;
    let other = env.new_thread("elsewhere").await;
    let route = |t: i64| format!("/api/agent/threads/{t}/worker");
    assert_eq!(call(&env, &key, "GET", &route(scratch), None).await, (200, json!({"state": "cold"})));
    env.call("POST", &format!("/api/threads/{scratch}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(scratch, 2).await;
    env.idle(scratch).await;
    let (_, all) = env.call("GET", "/api/workers", None).await;
    let (s, v) = call(&env, &key, "GET", &route(scratch), None).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["state"], all[scratch.to_string()]["state"]);
    assert_eq!(v["meta"]["model_id"], all[scratch.to_string()]["meta"]["model_id"]);
    assert!(v["meta"]["ctx_size"].as_i64().unwrap() > 0, "{v}");
    assert_eq!(call(&env, &key, "GET", &route(own), None).await.0, 200);
    assert_eq!(call(&env, &key, "GET", &route(other), None).await.0, 403);
    assert_eq!(call(&env, &w, "GET", &route(scratch), None).await.0, 403);
    assert_eq!(call(&env, &key, "GET", &route(999), None).await.0, 404);
}

#[tokio::test]
async fn items_owner_moves_between_person_and_agent_and_undoes() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let t = topic(&env, "alpha", "task").await;
    let id = add_item(&env, &w, "alpha", "check the backup").await;
    let url = format!("/api/agent/items/{id}/owner");
    let person_list = || nier::db::items::open_of_topic_for_person(&env.state.pool, t);
    let n = writes(&env).await.len();
    let (s, v) = call(&env, &w, "POST", &url, Some(json!({"owner": "agent", "dry_run": true}))).await;
    assert_eq!((s, v["plan"].as_array().map(Vec::len), v["changed"].as_bool()), (200, Some(1), Some(false)), "{v}");
    assert_eq!(v["item"]["owner"], "person");
    assert_eq!(person_list().await.unwrap().len(), 1);
    assert_eq!(writes(&env).await.len(), n);
    let (s, v) = call(&env, &w, "POST", &url, Some(json!({"owner": "agent"}))).await;
    let a = v["id"].as_i64().unwrap_or_else(|| panic!("{v}"));
    assert_eq!((s, v["item"]["owner"].as_str(), v["changed"].as_bool()), (200, Some("agent"), Some(true)), "{v}");
    assert!(v["hint"].as_str().unwrap().contains(&format!("/api/agent/undo/{a}")), "{v}");
    assert_eq!(writes(&env).await[0]["applied_id"].as_i64(), Some(a));
    assert!(person_list().await.unwrap().is_empty());
    let (_, list) = call(&env, &w, "GET", "/api/agent/sort/applied", None).await;
    assert_eq!((list[0]["action"].as_str(), list[0]["target"].as_str()), (Some("item_owner"), Some(id.to_string().as_str())), "{list}");
    let (s, v) = call(&env, &w, "POST", &url, Some(json!({"owner": "agent"}))).await;
    assert!(s == 200 && v["id"].is_null() && v["changed"] == false, "{v}");
    let (s, v) = call(&env, &w, "POST", &url, Some(json!({"owner": "agent", "dry_run": true}))).await;
    assert!(s == 200 && v["plan"].is_null() && v["hint"].as_str().unwrap().contains("already for the agent"), "{v}");
    let (s, v) = undo(&env, &w, a, true).await;
    assert_eq!((s, v["changes"].as_array().map(Vec::len)), (200, Some(1)), "{v}");
    assert_eq!(item(&env, &w, id).await["owner"], "agent");
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(item(&env, &w, id).await["owner"], "person");
    assert_eq!(person_list().await.unwrap().len(), 1);
    assert_eq!(undo(&env, &w, a, false).await.0, 409);

    let (_, v) = call(&env, &w, "POST", &url, Some(json!({"owner": "agent"}))).await;
    let b = v["id"].as_i64().unwrap();
    call(&env, &w, "POST", &format!("/api/agent/items/{id}/update"), Some(json!({"text": "check it twice"}))).await;
    let (s, v) = undo(&env, &w, b, false).await;
    assert_eq!(s, 409, "{v}");

    let id2 = add_item(&env, &w, "alpha", "second").await;
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id2}/owner"), Some(json!({"owner": "agent"}))).await;
    let c = v["id"].as_i64().unwrap();
    nier::db::items::set_owner(&env.state.pool, id2, "open", "person", 5).await.unwrap();
    let (s, v) = undo(&env, &w, c, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("changed since"), "{v}");
}

#[tokio::test]
async fn items_owner_refusals_are_the_same_in_dry_run_and_for_real() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let t = topic(&env, "alpha", "task").await;
    let id = add_item(&env, &w, "alpha", "x").await;
    let mk = |kind: &str, topic_id: Option<i64>, laposte: Option<&str>, source: Option<&str>| nier::db::items::NewItem {
        kind: kind.into(),
        short: kind.into(),
        text: kind.into(),
        topic_id,
        laposte_mid: laposte.map(Into::into),
        source_file: source.map(Into::into),
        source_line: source.map(|_| 3),
        source_text: source.map(Into::into),
        ..Default::default()
    };
    let question = nier::services::items::create(&env.state, mk("question", Some(t), None, None)).await.unwrap().id;
    let mail = nier::services::items::create(&env.state, mk("later", Some(t), Some("m1"), None)).await.unwrap().id;
    let todo = nier::services::items::create(&env.state, mk("later", Some(t), None, Some("topics/x.md"))).await.unwrap().id;
    let loose = nier::services::items::create(&env.state, mk("later", None, None, None)).await.unwrap().id;
    call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({}))).await;
    let closed = id;
    let cases = [(999, 404), (question, 400), (mail, 403), (todo, 403), (loose, 400), (closed, 409)];
    for (item_id, status) in cases {
        for dry in [true, false] {
            let (s, v) = call(&env, &w, "POST", &format!("/api/agent/items/{item_id}/owner"), Some(json!({"owner": "agent", "dry_run": dry}))).await;
            assert_eq!(s, status, "item {item_id} dry {dry}: {v}");
        }
    }
    let open = add_item(&env, &w, "alpha", "open one").await;
    for dry in [true, false] {
        let (s, _) = call(&env, &w, "POST", &format!("/api/agent/items/{open}/owner"), Some(json!({"owner": "robot", "dry_run": dry}))).await;
        assert_eq!(s, 400);
    }
    assert_eq!(item(&env, &w, open).await["owner"], "person");
}

#[tokio::test]
async fn an_item_write_after_the_person_answered_changes_nothing() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    let pool = &env.state.pool;
    let id = add_item(&env, &w, "alpha", "pick one").await;
    let t = topic_id(&env, "alpha").await;
    nier::db::items::select(pool, id, Some("done"), Some("my note"), 1).await.unwrap();
    assert!(!nier::db::items::close_from(pool, id, "open", "closed by the agent: x", nier::db::items::By::Agent, 2).await.unwrap());
    assert!(!nier::db::items::set_text_topic(pool, id, "open", "new", "new", t, 2).await.unwrap());
    assert!(!nier::db::items::set_owner(pool, id, "open", "agent", 2).await.unwrap());
    let row = nier::db::items::get(pool, id).await.unwrap().unwrap();
    assert_eq!(
        (row.state.as_str(), row.choice.as_deref(), row.note.as_deref(), row.text.as_str(), row.owner.as_str()),
        ("selected", Some("done"), Some("my note"), "pick one", "person")
    );
    assert!(nier::db::items::close_from(pool, id, "selected", "closed by the agent: x", nier::db::items::By::Agent, 3).await.unwrap());
}

#[tokio::test]
async fn an_item_undo_writes_only_if_the_item_is_still_as_recorded() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    topic(&env, "alpha", "task").await;
    let pool = &env.state.pool;
    let id = add_item(&env, &w, "alpha", "check the backup").await;
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/close"), Some(json!({}))).await;
    let a = v["id"].as_i64().unwrap();
    let closed = nier::services::item_change::ItemSnap::of(&nier::db::items::get(pool, id).await.unwrap().unwrap());
    let open = nier::services::item_change::ItemSnap { state: "open".into(), closed_line: None, closed_by: None, ..closed.clone() };
    sqlx::query("UPDATE items SET text = 'edited by the person' WHERE id = ?").bind(id).execute(pool).await.unwrap();
    assert!(!nier::db::items::restore_snap(pool, &closed, &open, 5).await.unwrap());
    let row = nier::db::items::get(pool, id).await.unwrap().unwrap();
    assert_eq!((row.state.as_str(), row.text.as_str()), ("closed", "edited by the person"));
    let (s, v) = undo(&env, &w, a, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("changed since"), "{v}");
    assert_eq!(undo(&env, &w, a, false).await.0, 409);
}

#[tokio::test]
async fn a_topic_undo_refuses_when_a_later_item_move_stands() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    for name in ["alpha", "beta", "gamma"] {
        topic(&env, name, "task").await;
    }
    let id = add_item(&env, &w, "alpha", "check the backup").await;
    let (_, v) = call(&env, &w, "POST", "/api/agent/topics/alpha/merge", Some(json!({"into": "beta", "dry_run": false}))).await;
    let merge = v["id"].as_i64().unwrap_or_else(|| panic!("{v}"));
    let (_, v) = call(&env, &w, "POST", &format!("/api/agent/items/{id}/update"), Some(json!({"topic": "gamma"}))).await;
    let moved = v["id"].as_i64().unwrap_or_else(|| panic!("{v}"));
    let (s, v) = undo(&env, &w, merge, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains(&moved.to_string()), "{v}");
    let gamma = topic_id(&env, "gamma").await;
    assert_eq!(nier::db::items::get(&env.state.pool, id).await.unwrap().unwrap().topic_id, Some(gamma));
    assert_eq!(undo(&env, &w, moved, false).await.0, 200);
    let (s, v) = undo(&env, &w, merge, false).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(nier::db::items::get(&env.state.pool, id).await.unwrap().unwrap().topic_id, Some(topic_id(&env, "alpha").await));
}

#[tokio::test]
async fn the_agent_route_creates_a_topic_on_a_chosen_engine() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let (s, v) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "on-agy", "kind": "task", "engine": "agy"}))).await;
    assert_eq!(s, 200, "{v}");
    let id = v["topic"]["id"].as_i64().unwrap();
    assert_eq!(v["topic"]["default_engine"], "agy");
    let row = nier::db::topics::threads_of_topic(&env.state.pool, id).await.unwrap();
    assert_eq!(row[0].engine, "agy");
    let (s, _) = call(&env, &w, "POST", "/api/agent/topics", Some(json!({"name": "bad", "kind": "task", "engine": "gemini"}))).await;
    assert_eq!(s, 400);
    let (s, v) = call(&env, &w, "GET", &format!("/api/agent/topics/{id}"), None).await;
    assert_eq!((s, v["default_engine"].as_str()), (200, Some("agy")));
}

#[tokio::test]
async fn every_open_item_is_listed_without_a_limit_and_a_limit_still_counts() {
    let env = common::env().await;
    let (w, _) = keys(&env).await;
    let t = topic(&env, "alpha", "task").await;
    for i in 0..120 {
        let item = nier::db::items::NewItem { kind: "later".into(), short: format!("s{i}"), text: format!("job {i}"), topic_id: Some(t), ..Default::default() };
        nier::db::items::insert(&env.state.pool, &item, i).await.unwrap();
    }
    let (_, all) = call(&env, &w, "GET", "/api/agent/items", None).await;
    assert_eq!(all.as_array().unwrap().len(), 120);
    let (_, some) = call(&env, &w, "GET", "/api/agent/items?limit=7", None).await;
    assert_eq!(some.as_array().unwrap().len(), 7);
}
