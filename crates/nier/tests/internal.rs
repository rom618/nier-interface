mod common;
use nier::cli::uclient::{InternalCaller, SocketCaller};
use nier::cli::{hook, mcp};
use nier::services::bugs::BugKind;
use nier::services::pending::{self, AnswerIn};
use nier::services::workers::token_hash;
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

struct Rig {
    env: common::Env,
    socket: std::path::PathBuf,
    thread: i64,
}

async fn rig() -> Rig {
    let env = common::env().await;
    let thread = env.new_thread("alpha").await;
    add_worker(&env, thread, 77, "tok-alpha").await;
    let socket = env.state.config.socket_path.clone();
    let state = env.state.clone();
    let path = socket.clone();
    tokio::spawn(async move { nier::internal::serve_at(state, &path).await.unwrap() });
    for _ in 0..100 {
        #[cfg(unix)]
        let ready = socket.exists();
        // A named pipe is not a file: it is ready once it can be opened.
        #[cfg(windows)]
        let ready = nier::platform::ipc::connect(&socket).await.is_ok();
        if ready {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Rig { env, socket, thread }
}

async fn add_worker(env: &common::Env, thread: i64, id: i64, token: &str) {
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (?, ?, 'fake', ?, ?, 'warm', 1, 1)")
        .bind(id)
        .bind(thread)
        .bind(format!("nier-{id}"))
        .bind(token_hash(token))
        .execute(&env.state.pool)
        .await
        .unwrap();
}

fn caller(rig: &Rig, token: &str) -> SocketCaller {
    SocketCaller { socket: rig.socket.clone(), token: token.into() }
}

async fn open_pending(rig: &Rig) -> Value {
    for _ in 0..200 {
        let (_, list) = rig.env.call("GET", "/api/pending", None).await;
        if let Some(first) = list.as_array().and_then(|a| a.first()) {
            return first.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no pending item appeared");
}

async fn open_pending_via_db(rig: &Rig) -> i64 {
    for _ in 0..200 {
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM pending WHERE answered IS NULL").fetch_all(&rig.env.state.pool).await.unwrap();
        if let Some(id) = ids.first() {
            return *id;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no pending row appeared");
}

async fn blocking_item(rig: &Rig) -> serde_json::Value {
    for _ in 0..200 {
        let (_, list) = rig.env.call("GET", "/api/items", None).await;
        if let Some(item) = list.as_array().unwrap().iter().find(|i| i["blocking"] == true) {
            return item.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no blocking item appeared");
}

#[cfg(unix)]
#[tokio::test]
async fn socket_is_private() {
    let rig = rig().await;
    let mode = std::fs::metadata(&rig.socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let _ = open_pending;
}

#[tokio::test]
async fn button_valid_unknown_verb_unknown_token_and_wrong_route() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let (s, v) = c.call("POST", "/internal/button", Some(json!({"verb": "status", "text": "compiling"}))).await.unwrap();
    assert_eq!((s, v["shown"].as_bool()), (200, Some(true)));
    let events = rig.env.events(rig.thread).await;
    assert_eq!(events[0]["kind"], "button");
    assert_eq!(events[0]["body"]["text"], "compiling");
    let (_, list) = rig.env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["last_line"], "compiling");

    let (s, _) = c.call("POST", "/internal/button", Some(json!({"verb": "nonsense", "text": "x"}))).await.unwrap();
    assert_eq!(s, 400);
    assert_eq!(rig.env.sink.count_of(BugKind::ButtonUnknown), 1);
    let (s, v) = c.call("POST", "/internal/button", Some(json!({"verb": "help", "text": "x"}))).await.unwrap();
    assert_eq!(s, 400);
    assert!(v.to_string().contains("todo-for-you"));
    assert_eq!(rig.env.sink.count_of(BugKind::ButtonUnknown), 1);

    let (s, _) = caller(&rig, "wrong").call("POST", "/internal/button", Some(json!({"verb": "status", "text": "x"}))).await.unwrap();
    assert_eq!(s, 401);
    assert_eq!(rig.env.sink.count_of(BugKind::ButtonFromUnknownWorker), 1);

    let (s, _) = c.call("GET", "/api/topics", None).await.unwrap();
    assert_eq!(s, 404);
    let (s, _) = c.call("POST", "/api/pending/1/answer", Some(json!({"allow": true}))).await.unwrap();
    assert_eq!(s, 404);
    let (s, _) = c.call("POST", "/internal/nothing", None).await.unwrap();
    assert_eq!(s, 404);
}

#[tokio::test]
async fn history_is_scoped_to_the_workers_topic() {
    let rig = rig().await;
    let other = rig.env.new_thread("beta").await;
    for (t, text) in [(rig.thread, "we chose sqlite for storage"), (other, "we chose postgres for storage")] {
        nier::services::conversation::append(&rig.env.state, nier::services::conversation::Append { thread_id: t, kind: "user_text", role: "user", body: json!({"text": text}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    }
    let c = caller(&rig, "tok-alpha");
    let (s, v) = c.call("GET", "/internal/history?q=storage", None).await.unwrap();
    assert_eq!(s, 200);
    let hits = v["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0]["text"].as_str().unwrap().contains("sqlite"));
    let (_, v) = c.call("GET", "/internal/history?q=postgres", None).await.unwrap();
    assert!(v["hits"].as_array().unwrap().is_empty());
    let (s, _) = caller(&rig, "nope").call("GET", "/internal/history?q=storage", None).await.unwrap();
    assert_eq!(s, 401);
}

#[tokio::test]
async fn search_all_reaches_other_topics_but_never_private_ones() {
    let rig = rig().await;
    let other = rig.env.new_thread("beta").await;
    let hidden = rig.env.new_thread("diary").await;
    sqlx::query("UPDATE topics SET private = 1 WHERE name = 'diary'").execute(&rig.env.state.pool).await.unwrap();
    sqlx::query("UPDATE threads SET archived = 1 WHERE id = ?").bind(other).execute(&rig.env.state.pool).await.unwrap();
    for (t, text) in [(other, "the gitlab service accounts are in the vault"), (hidden, "my gitlab service accounts password")] {
        nier::services::conversation::append(&rig.env.state, nier::services::conversation::Append { thread_id: t, kind: "assistant_text", role: "assistant", body: json!({"text": text}), internal: false, source_uuid: None, ts: Some(1_796_032_800_000) }).await.unwrap();
    }
    let c = caller(&rig, "tok-alpha");
    let (s, v) = c.call("GET", "/internal/search-all?q=gitlab%20service", None).await.unwrap();
    assert_eq!(s, 200);
    let hits = v["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["topic_name"], "beta");
    let id = hits[0]["event_id"].as_i64().unwrap();
    let out = mcp::call_tool("search_all", &json!({"query": "gitlab service"}), &c).await;
    assert_eq!(out["isError"], false);
    assert_eq!(out["content"][0]["text"].as_str().unwrap(), format!("beta › beta (2026-11-30 10:00 UTC) [archived] #{id}: the [gitlab] [service] accounts are in the vault"));
    assert_eq!(mcp::call_tool("search_all", &json!({"query": "password"}), &c).await["content"][0]["text"], "no matches");
    let (s, _) = caller(&rig, "nope").call("GET", "/internal/search-all?q=gitlab", None).await.unwrap();
    assert_eq!(s, 401);
}

#[tokio::test]
async fn history_returns_whole_messages_in_time_order_and_one_event_by_id_inside_the_topic() {
    let rig = rig().await;
    let other = rig.env.new_thread("beta").await;
    let long = format!("the decision was sqlite {} and that is final", "because of reasons ".repeat(40));
    let secret = "postgres decision elsewhere";
    for (t, text, ts) in [(rig.thread, long.as_str(), 2_000_000_000_000_i64), (rig.thread, "an earlier sqlite remark", 1_000_000_000_000), (other, secret, 1_500_000_000_000)] {
        nier::services::conversation::append(&rig.env.state, nier::services::conversation::Append { thread_id: t, kind: "user_text", role: "user", body: json!({"text": text}), internal: false, source_uuid: None, ts: Some(ts) }).await.unwrap();
    }
    let c = caller(&rig, "tok-alpha");
    let (_, v) = c.call("GET", "/internal/history?q=sqlite", None).await.unwrap();
    let hits = v["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0]["text"], "an earlier sqlite remark");
    assert_eq!(hits[0]["when"], "2001-09-09 01:46 UTC");
    assert_eq!(hits[1]["text"].as_str().unwrap(), long);
    assert!(hits[1]["seq"].as_i64().unwrap() > 0);
    let id = hits[1]["event_id"].as_i64().unwrap();
    let (s, v) = c.call("GET", &format!("/internal/history/event?id={id}"), None).await.unwrap();
    assert_eq!((s, v["event"]["text"].as_str().unwrap()), (200, long.as_str()));
    let tool = mcp::call_tool("history_event", &json!({"id": id}), &c).await;
    assert_eq!(tool["isError"], false);
    assert!(tool["content"][0]["text"].as_str().unwrap().ends_with(long.as_str()));
    assert_eq!(mcp::call_tool("history_event", &json!({}), &c).await["isError"], true);
    let (_, v) = c.call("GET", "/internal/history?q=postgres", None).await.unwrap();
    assert!(v["hits"].as_array().unwrap().is_empty());
    let foreign: i64 = sqlx::query_scalar("SELECT id FROM events WHERE body_json LIKE '%postgres%'").fetch_one(&rig.env.state.pool).await.unwrap();
    let (s, _) = c.call("GET", &format!("/internal/history/event?id={foreign}"), None).await.unwrap();
    assert_eq!(s, 404);
    let (s, _) = caller(&rig, "nope").call("GET", &format!("/internal/history/event?id={id}"), None).await.unwrap();
    assert_eq!(s, 401);
    let huge = "x".repeat(3000);
    nier::services::conversation::append(&rig.env.state, nier::services::conversation::Append { thread_id: rig.thread, kind: "assistant_text", role: "assistant", body: json!({"text": format!("hugeword {huge}")}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    let (_, v) = c.call("GET", "/internal/history?q=hugeword", None).await.unwrap();
    let t = v["hits"][0]["text"].as_str().unwrap();
    assert_eq!(t.chars().count(), 2003);
    assert!(t.ends_with("..."));
}

#[tokio::test]
async fn permission_is_held_until_answered_allow_and_deny() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let held = tokio::spawn(async move { c.call("POST", "/internal/permission", Some(json!({"tool_name": "Bash", "tool_input": {"command": "ls -la"}, "session_id": "s"}))).await.unwrap() });
    let id = open_pending_via_db(&rig).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!held.is_finished());
    let out = pending::answer(&rig.env.state, id, AnswerIn { allow: Some(true), choice: None, text: None, answers: None }, "sess").await.unwrap();
    assert!(out.delivered);
    let (s, v) = held.await.unwrap();
    assert_eq!((s, v), (200, json!({"allow": true})));
    assert!(matches!(pending::answer(&rig.env.state, id, AnswerIn { allow: Some(true), choice: None, text: None, answers: None }, "sess").await, Err(nier::error::ServiceError::Conflict(_))));

    let c = caller(&rig, "tok-alpha");
    let held = tokio::spawn(async move { c.call("POST", "/internal/permission", Some(json!({"tool_name": "Bash", "tool_input": {"command": "rm x"}}))).await.unwrap() });
    for _ in 0..200 {
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM pending WHERE answered IS NULL").fetch_all(&rig.env.state.pool).await.unwrap();
        if let Some(id) = ids.first() {
            pending::answer(&rig.env.state, *id, AnswerIn { allow: Some(false), choice: None, text: None, answers: None }, "sess").await.unwrap();
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (_, v) = held.await.unwrap();
    assert_eq!(v["allow"], false);
    assert!(v["message"].as_str().unwrap().contains("refused"));
}

#[tokio::test]
async fn permission_hook_that_vanishes_is_reported_and_its_prompt_expires() {
    let rig = rig().await;
    #[cfg(unix)]
    let mut stream = tokio::net::UnixStream::connect(&rig.socket).await.unwrap();
    #[cfg(windows)]
    let mut stream = nier::platform::ipc::connect(&rig.socket).await.unwrap();
    let body = json!({"tool_name": "Bash"}).to_string();
    let req = format!("POST /internal/permission HTTP/1.1\r\nHost: nier\r\nX-Nier-Worker: tok-alpha\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    stream.write_all(req.as_bytes()).await.unwrap();
    let id = open_pending_via_db(&rig).await;
    drop(stream);
    for _ in 0..200 {
        if rig.env.sink.count_of(BugKind::PermissionHookLost) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(rig.env.sink.count_of(BugKind::PermissionHookLost), 1);
    for _ in 0..200 {
        if pending::list_open(&rig.env.state).await.unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(pending::list_open(&rig.env.state).await.unwrap().is_empty());
    let events = rig.env.wait_events(rig.thread, 1).await;
    assert!(events.iter().any(|e| e["kind"] == "notice" && e["body"]["text"] == pending::expired_notice("Run Bash: ", pending::WHY_HOOK_GONE).as_str()), "{events:?}");
    assert!(matches!(pending::answer(&rig.env.state, id, AnswerIn { allow: Some(true), choice: None, text: None, answers: None }, "sess").await, Err(nier::error::ServiceError::Conflict(_))));
}

#[tokio::test]
async fn question_button_opens_pending_and_answer_reaches_the_worker() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let (s, v) = c.call("POST", "/internal/button", Some(json!({"verb": "question", "text": "Which db?"}))).await.unwrap();
    assert_eq!(s, 200);
    let id = v["pending_id"].as_i64().unwrap();
    let out = pending::answer(&rig.env.state, id, AnswerIn { allow: None, choice: Some("sqlite".into()), text: None, answers: None }, "sess").await.unwrap();
    assert!(out.answered && out.delivered);
    let events = rig.env.wait_events(rig.thread, 3).await;
    assert!(events.iter().any(|e| e["kind"] == "user_text" && e["body"]["text"].as_str().unwrap().contains("sqlite")));
    assert!(matches!(pending::answer(&rig.env.state, id, AnswerIn { allow: None, choice: None, text: None, answers: None }, "s").await, Err(nier::error::ServiceError::Conflict(_))));
}

#[tokio::test]
async fn mcp_server_talks_to_the_socket() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let input = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "signal", "arguments": {"verb": "status", "text": "from mcp"}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "signal", "arguments": {"verb": "bogus", "text": "x"}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "history_search", "arguments": {"query": "from mcp"}}}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "nothing"}),
        json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "topic_items", "arguments": {}}}),
    ]
    .iter()
    .map(|v| v.to_string())
    .collect::<Vec<_>>()
    .join("\n");
    let (mut out_w, out_r) = tokio::io::duplex(65536);
    mcp::serve(BufReader::new(input.as_bytes()), &mut out_w, &c).await.unwrap();
    drop(out_w);
    let mut lines = BufReader::new(out_r).lines();
    let mut replies = Vec::new();
    while let Some(l) = lines.next_line().await.unwrap() {
        replies.push(serde_json::from_str::<Value>(&l).unwrap());
    }
    assert_eq!(replies.len(), 7);
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "nier");
    let names: Vec<&str> = replies[1]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["signal", "history_search", "history_event", "topic_items", "topic_list", "message_topic", "search_all", "task_add", "task_set", "task_list"]);
    assert_eq!(replies[2]["result"]["isError"], false);
    assert_eq!(replies[3]["result"]["isError"], true);
    assert!(replies[4]["result"]["content"][0]["text"].as_str().unwrap().contains("(seq 1, "), "{:?}", replies[4]);
    assert!(replies[4]["result"]["content"][0]["text"].as_str().unwrap().ends_with("from mcp"), "{:?}", replies[4]);
    assert_eq!(replies[5]["error"]["code"], -32601);
    assert_eq!(replies[6]["result"]["isError"], false);
    assert_eq!(replies[6]["result"]["content"][0]["text"], "no open items");
}

#[tokio::test]
async fn message_topic_reaches_the_other_topics_agent_by_name_or_slot_and_refuses_loops() {
    let rig = rig().await;
    let beta = rig.env.new_thread("beta").await;
    let c = caller(&rig, "tok-alpha");
    let (s, v) = c.call("POST", "/internal/message", Some(json!({"topic": "Beta", "text": "hello beta"}))).await.unwrap();
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["topic_name"].as_str(), v["thread_id"].as_i64()), (Some("beta"), Some(beta)));
    let events = rig.env.wait_events(beta, 1).await;
    let text = events.iter().find(|e| e["kind"] == "user_text").unwrap()["body"]["text"].as_str().unwrap().to_string();
    assert!(text.starts_with(nier::services::topic_messages::HEADER_PREFIX) && text.contains("\"alpha\"") && text.ends_with("hello beta"), "{text}");
    let mut tmux: Option<String> = None;
    for _ in 0..200 {
        tmux = sqlx::query_scalar("SELECT tmux_name FROM workers WHERE thread_id = ? ORDER BY id DESC LIMIT 1").bind(beta).fetch_optional(&rig.env.state.pool).await.unwrap();
        if tmux.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(tmux.is_some(), "the asleep topic got a worker");

    let beta_topic: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(beta).fetch_one(&rig.env.state.pool).await.unwrap();
    let slot: i64 = sqlx::query_scalar("SELECT slot FROM slots WHERE topic_id = ?").bind(beta_topic).fetch_one(&rig.env.state.pool).await.unwrap();
    let (s, v) = c.call("POST", "/internal/message", Some(json!({"slot": slot, "text": "by slot"}))).await.unwrap();
    assert_eq!((s, v["thread_id"].as_i64()), (200, Some(beta)), "{v}");

    let (s, _) = c.call("POST", "/internal/message", Some(json!({"topic": "alpha", "text": "me"}))).await.unwrap();
    assert_eq!(s, 400, "a message to its own conversation is refused");
    let (s, _) = c.call("POST", "/internal/message", Some(json!({"topic": "nowhere", "text": "x"}))).await.unwrap();
    assert_eq!(s, 400);
    let (s, _) = c.call("POST", "/internal/message", Some(json!({"slot": 20, "text": "x"}))).await.unwrap();
    assert_eq!(s, 400);
    for i in 2..10 {
        let (s, _) = c.call("POST", "/internal/message", Some(json!({"topic": beta_topic, "text": format!("n{i}")}))).await.unwrap();
        assert_eq!(s, 200);
    }
    let (s, v) = c.call("POST", "/internal/message", Some(json!({"topic": beta_topic, "text": "one too many"}))).await.unwrap();
    assert_eq!(s, 409, "{v}");
    let (s, _) = caller(&rig, "tok-nobody").call("POST", "/internal/message", Some(json!({"topic": "beta", "text": "x"}))).await.unwrap();
    assert_eq!(s, 401);
}

#[tokio::test]
async fn hook_command_prints_decision_after_answer_and_a_deny_when_unreachable() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "session_id": "s"}).to_string();
    let run = tokio::spawn(async move { hook::run(&payload, &c).await });
    let id = open_pending_via_db(&rig).await;
    pending::answer(&rig.env.state, id, AnswerIn { allow: Some(true), choice: None, text: None, answers: None }, "sess").await.unwrap();
    let out = run.await.unwrap();
    assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow");
    let dead = SocketCaller { socket: rig.env.dir.path().join("none.sock"), token: "t".into() };
    let down = hook::run_with("{}", &dead, Duration::from_millis(10), Duration::from_millis(50)).await;
    assert_eq!(down["hookSpecificOutput"]["decision"], json!({"behavior": "deny", "message": "Nier is not reachable; nobody can answer this permission."}));
    assert_eq!(hook::run_with("not json", &dead, Duration::from_millis(10), Duration::from_millis(50)).await["hookSpecificOutput"]["decision"]["behavior"], "deny");
    let stranger = caller(&rig, "tok-nobody");
    let refused = hook::run("{}", &stranger).await;
    assert_eq!(refused["hookSpecificOutput"]["decision"]["behavior"], "deny");
    assert!(refused["hookSpecificOutput"]["decision"]["message"].as_str().unwrap().contains("nobody can answer it"), "{refused}");
}

#[tokio::test]
async fn question_choices_and_permission_summary_reach_the_api() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    c.call("POST", "/internal/button", Some(json!({"verb": "question", "text": "Which db?", "data": {"choices": ["sqlite", {"id": "pg", "label": "Postgres"}], "allow_other": false}}))).await.unwrap();
    let (_, list) = rig.env.call("GET", "/api/pending", None).await;
    assert_eq!(list[0]["choices"], json!([{"id": "sqlite", "label": "sqlite"}, {"id": "pg", "label": "Postgres"}]));
    assert_eq!(list[0]["allow_other"], false);
    assert_eq!(list[0]["summary"], "Which db?");
}

#[tokio::test]
async fn buttons_create_items_and_are_validated() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let (s, v) = c.call("POST", "/internal/button", Some(json!({"verb": "propose-topic", "text": "split ciel off", "data": {"name": "ciel", "kind": "area"}}))).await.unwrap();
    assert_eq!(s, 200);
    let id = v["item_id"].as_i64().unwrap();
    let (_, list) = rig.env.call("GET", "/api/items", None).await;
    let item = list.as_array().unwrap().iter().find(|i| i["id"] == id).unwrap().clone();
    assert_eq!(item["kind"], "proposal");
    assert_eq!(item["blocking"], false);
    assert_eq!(item["choices"][0]["id"], "accept");
    assert!(item["body"].as_str().unwrap().contains("ciel"));
    let (s, _) = c.call("POST", "/internal/button", Some(json!({"verb": "propose-topic", "text": "no name"}))).await.unwrap();
    assert_eq!(s, 400);
    let (s, _) = c.call("POST", "/internal/button", Some(json!({"verb": "status", "text": ""}))).await.unwrap();
    assert_eq!(s, 400);
    assert_eq!(rig.env.sink.count_of(BugKind::ButtonUnknown), 0);
    let (s, v) = c.call("POST", "/internal/button", Some(json!({"verb": "run-script", "text": "install deps", "data": {"cmd": "/tmp/x.sh", "sudo": true, "what": "installs", "blocking": true}}))).await.unwrap();
    assert_eq!(s, 200);
    let (_, list) = rig.env.call("GET", &format!("/api/items?blocking=true"), None).await;
    let script = list.as_array().unwrap().iter().find(|i| i["id"] == v["item_id"]).unwrap().clone();
    assert_eq!((script["kind"].as_str(), script["sudo"].as_bool(), script["cmd"].as_str()), (Some("script"), Some(true), Some("/tmp/x.sh")));
    let (s, v) = c.call("POST", "/internal/button", Some(json!({"verb": "run-script", "text": "Give 32 folders back to dev", "data": {"cmd": "/home/rom/pending/give-back.sh --all", "sudo": true}}))).await.unwrap();
    assert_eq!(s, 200);
    let (_, list) = rig.env.call("GET", "/api/items", None).await;
    let bare = list.as_array().unwrap().iter().find(|i| i["id"] == v["item_id"]).unwrap().clone();
    assert_eq!((bare["name"].as_str(), bare["what"].as_str(), bare["cmd"].as_str(), bare["sudo"].as_bool()), (Some("give-back.sh"), Some("Give 32 folders back to dev"), Some("/home/rom/pending/give-back.sh --all"), Some(true)), "a script without name and what is named from its command and described by its text");
    let (_, topics) = rig.env.call("GET", "/api/topics", None).await;
    assert_eq!(topics[0]["threads"][0]["live"], "blocked_on_you");
    let (s, v) = c.call("POST", "/internal/button", Some(json!({"verb": "todo-for-you", "text": "renew the domain"}))).await.unwrap();
    assert_eq!(s, 200);
    assert!(v["item_id"].as_i64().is_some());
}

async fn todo_item(rig: &Rig, topic: i64, kind: &str, text: &str) -> i64 {
    let n = nier::db::items::NewItem { kind: kind.into(), short: text.into(), text: text.into(), topic_id: Some(topic), allow_other: true, ..Default::default() };
    nier::services::items::create(&rig.env.state, n).await.unwrap().id
}

#[tokio::test]
async fn uc_todo_6_item_done_closes_agent_items_of_its_topic_only() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let (_, topics) = rig.env.call("GET", "/api/topics", None).await;
    let own = topics[0]["id"].as_i64().unwrap();
    rig.env.new_thread("beta").await;
    let (_, topics) = rig.env.call("GET", "/api/topics", None).await;
    let other = topics.as_array().unwrap().iter().find(|t| t["name"] == "beta").unwrap()["id"].as_i64().unwrap();
    let made = |verb: &str, text: &str| json!({"verb": verb, "text": text});
    let (_, v) = c.call("POST", "/internal/button", Some(made("todo-for-you", "renew the domain"))).await.unwrap();
    let later = v["item_id"].as_i64().unwrap();
    let (_, v) = c.call("POST", "/internal/button", Some(made("check-this", "look at the page"))).await.unwrap();
    let check = v["item_id"].as_i64().unwrap();
    let foreign = todo_item(&rig, other, "later", "not mine").await;
    let decision = todo_item(&rig, own, "decision", "pick one").await;
    let api = todo_item(&rig, own, "later", "added through the agent API").await;
    let sibling = nier::db::topics::insert_thread(&rig.env.state.pool, own, None, "Earlier session", 0, "claude-code", 1).await.unwrap();
    let n = nier::db::items::NewItem { kind: "check".into(), short: "from a sibling".into(), text: "from a sibling".into(), topic_id: Some(own), thread_id: Some(sibling.id), allow_other: true, ..Default::default() };
    let theirs_here = nier::services::items::create(&rig.env.state, n).await.unwrap().id;
    let n = nier::db::items::NewItem { kind: "check".into(), short: "imported".into(), text: "imported".into(), topic_id: Some(own), allow_other: true, source_file: Some("topics/alpha.md".into()), source_line: Some(3), source_text: Some("- [ ] imported".into()), ..Default::default() };
    let imported = nier::services::items::create(&rig.env.state, n).await.unwrap().id;

    let (s, v) = c.call("GET", "/internal/items", None).await.unwrap();
    assert_eq!(s, 200);
    let ids: Vec<i64> = v["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, vec![later, check, api, theirs_here, imported]);

    let press = |id: Value| json!({"verb": "item-done", "text": "shipped it", "data": {"id": id}});
    let (s, _) = c.call("POST", "/internal/button", Some(press(json!(foreign)))).await.unwrap();
    assert_eq!(s, 400);
    let (s, _) = c.call("POST", "/internal/button", Some(press(json!(decision)))).await.unwrap();
    assert_eq!(s, 400);
    let (s, v) = c.call("POST", "/internal/button", Some(press(json!(api)))).await.unwrap();
    assert_eq!(s, 200, "an item the agent API added to this topic is the worker's to close: {v}");
    let (s, v) = c.call("POST", "/internal/button", Some(press(json!(theirs_here)))).await.unwrap();
    assert_eq!(s, 200, "an item another thread of this topic created is the worker's to close: {v}");
    let (s, v) = c.call("POST", "/internal/button", Some(press(json!(imported)))).await.unwrap();
    assert_eq!(s, 403, "an imported TODO line stays open: {v}");
    assert!(v.to_string().contains("imported from topics/alpha.md"), "{v}");
    let page = tempfile::tempdir().unwrap();
    let file = page.path().join("todo.md");
    std::fs::write(&file, "# T\n\n- [ ] still open\n- [x] ticked\n").unwrap();
    let mut gone = Vec::new();
    for raw in ["- [ ] still open", "- [ ] ticked", "- [ ] removed"] {
        let n = nier::db::items::NewItem { kind: "later".into(), short: raw.into(), text: raw.into(), topic_id: Some(own), allow_other: true, source_file: Some(file.to_string_lossy().into_owned()), source_line: Some(3), source_text: Some(raw.into()), ..Default::default() };
        gone.push(nier::services::items::create(&rig.env.state, n).await.unwrap().id);
    }
    let n = nier::db::items::NewItem { kind: "later".into(), short: "page deleted".into(), text: "page deleted".into(), topic_id: Some(own), allow_other: true, source_file: Some(page.path().join("gone.md").to_string_lossy().into_owned()), source_line: Some(1), source_text: Some("- [ ] page deleted".into()), ..Default::default() };
    gone.push(nier::services::items::create(&rig.env.state, n).await.unwrap().id);
    let (s, v) = c.call("POST", "/internal/button", Some(press(json!(gone[0])))).await.unwrap();
    assert_eq!(s, 403, "an imported line still open in its file stays open: {v}");
    for id in &gone[1..] {
        let (s, v) = c.call("POST", "/internal/button", Some(press(json!(id)))).await.unwrap();
        assert_eq!(s, 200, "an imported line ticked or gone from its file is the agent's to close: {v}");
    }
    let (s, _) = c.call("POST", "/internal/button", Some(press(json!(9999)))).await.unwrap();
    assert_eq!(s, 400);
    let (s, _) = c.call("POST", "/internal/button", Some(json!({"verb": "item-done", "text": "x"}))).await.unwrap();
    assert_eq!(s, 400);
    let (s, v) = c.call("POST", "/internal/button", Some(press(json!(later)))).await.unwrap();
    assert_eq!((s, v["item_id"].as_i64()), (200, Some(later)));
    let (s, _) = c.call("POST", "/internal/button", Some(press(json!(check.to_string())))).await.unwrap();
    assert_eq!(s, 200);
    let (s, _) = c.call("POST", "/internal/button", Some(press(json!(later)))).await.unwrap();
    assert_eq!(s, 409);

    let (_, all) = rig.env.call("GET", &format!("/api/items?topic={own}&all=true"), None).await;
    let closed = all.as_array().unwrap().iter().find(|i| i["id"] == later).unwrap().clone();
    assert_eq!(closed["state"], "closed");
    assert_eq!(closed["closed"]["line"], "done by the agent: shipped it");
    let (_, theirs) = rig.env.call("GET", &format!("/api/items?topic={other}"), None).await;
    assert_eq!(theirs[0]["state"], "open");
    let (_, v) = c.call("GET", "/internal/items", None).await.unwrap();
    let left: Vec<i64> = v["items"].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(left, vec![imported, gone[0]]);
}

#[tokio::test]
async fn topic_items_needs_a_known_worker_token() {
    let rig = rig().await;
    let (s, _) = caller(&rig, "wrong").call("GET", "/internal/items", None).await.unwrap();
    assert_eq!(s, 401);
}

#[tokio::test]
async fn ask_user_question_is_shown_as_a_form_and_its_answers_reach_claude_code() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let questions = json!([
        {"question": "Pick a color?", "header": "Color", "options": [{"label": "Red", "description": "warm"}, {"label": "Blue", "description": "cold"}], "multiSelect": false},
        {"question": "Pick fruits?", "header": "Fruit", "options": [{"label": "Apple"}, {"label": "Pear"}, {"label": "Plum"}], "multiSelect": true}
    ]);
    let payload = json!({"hook_event_name": "PermissionRequest", "tool_name": "AskUserQuestion", "tool_input": {"questions": questions}, "session_id": "s"}).to_string();
    let run = tokio::spawn(async move { hook::run(&payload, &c).await });
    open_pending_via_db(&rig).await;
    let item = blocking_item(&rig).await;
    assert_eq!(item["kind"], "question", "an AskUserQuestion must be a question form, not a permission or a refusal");
    assert_eq!(item["questions"], questions);
    let (s, _) = rig.env.call("POST", &format!("/api/items/{}/answer", item["id"]), Some(json!({"answers": {"Pick a color?": "Blue", "Pick fruits?": "Apple, Plum"}}))).await;
    assert_eq!(s, 200);
    let out = run.await.unwrap();
    let d = &out["hookSpecificOutput"]["decision"];
    assert_eq!(d["behavior"], "allow");
    assert_eq!(d["updatedInput"]["questions"], questions);
    assert_eq!(d["updatedInput"]["answers"], json!({"Pick a color?": "Blue", "Pick fruits?": "Apple, Plum"}));
}

#[tokio::test]
async fn status_line_hook_sets_the_meta_that_the_snapshot_and_the_stream_show() {
    let rig = rig().await;
    rig.env.call("POST", &format!("/api/threads/{}/messages", rig.thread), Some(json!({"text": "hi"}))).await;
    rig.env.wait_events(rig.thread, 2).await;
    let token = rig.env.engine.spec(&rig.env.engine.names()[0]).unwrap().env.iter().find(|(k, _)| k == "NIER_WORKER_TOKEN").unwrap().1.clone();
    let c = caller(&rig, &token);
    let mut rx = rig.env.state.bus.subscribe();
    let stdin = json!({"model": {"id": "claude-haiku-5-5", "display_name": "Haiku 5.5"}, "effort": {"level": "low"}, "context_window": {"context_window_size": 200000, "used_percentage": 40}, "prompt_cache": {"warm": true, "expires_at": 1796000000}}).to_string();
    common::wait_for("the two context reads of the turn", async || rig.env.engine.context_reads() == 2).await;
    let reads = rig.env.engine.context_reads();
    hook::run_status(&stdin, &c).await;
    assert_eq!(rig.env.engine.context_reads(), reads + 1);
    let (_, snap) = rig.env.call("GET", "/api/workers", None).await;
    let meta = &snap[rig.thread.to_string()]["meta"];
    assert_eq!((meta["source"].as_str(), meta["model_name"].as_str(), meta["effort"].as_str(), meta["ctx_pct"].as_f64()), (Some("status"), Some("Haiku 5.5"), Some("low"), Some(40.0)));
    assert_eq!(meta["ctx_used"], 80000);
    let mut seen = 0;
    while let Ok(m) = rx.try_recv() {
        if let nier::services::stream::StreamMsg::WorkerMeta { thread_id, meta } = m
            && thread_id == rig.thread
            && meta.source == "status"
            && meta.model_name == "Haiku 5.5"
        {
            seen += 1;
        }
    }
    assert_eq!(seen, 1);
    hook::run_status(&stdin, &c).await;
    while let Ok(m) = rx.try_recv() {
        if let nier::services::stream::StreamMsg::WorkerMeta { meta, .. } = m {
            assert!(!(meta.source == "status" && meta.model_name == "Haiku 5.5"), "unchanged meta is not sent again");
        }
    }
}

#[tokio::test]
async fn topic_list_tool_lists_active_topics_without_chat_and_run_topics() {
    let rig = rig().await;
    rig.env.new_thread("photos").await;
    nier::services::topics::ensure_chat(&rig.env.state).await.unwrap();
    let (_, archived) = rig.env.call("POST", "/api/topics", Some(json!({"name": "old-stuff", "kind": "task"}))).await;
    rig.env.call("POST", &format!("/api/topics/{}/archive", archived["id"]), None).await;
    let c = caller(&rig, "tok-alpha");
    let (s, v) = c.call("GET", "/internal/topics", None).await.unwrap();
    assert_eq!(s, 200);
    let names: Vec<&str> = v["topics"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"photos") && names.contains(&"alpha"), "{names:?}");
    assert!(!names.contains(&"Chat") && !names.contains(&"old-stuff"), "{names:?}");
    let out = mcp::call_tool("topic_list", &json!({}), &c).await;
    assert!(out["content"][0]["text"].as_str().unwrap().contains("photos"));
    let none = SocketCaller { socket: rig.socket.clone(), token: "wrong".into() };
    assert_eq!(none.call("GET", "/internal/topics", None).await.unwrap().0, 401);
}

#[tokio::test]
async fn a_repeated_button_returns_the_open_item_and_adds_no_line() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let press = |verb: &str, text: &str| json!({"verb": verb, "text": text});
    let (s, first) = c.call("POST", "/internal/button", Some(press("todo-for-you", "Renew the  domain"))).await.unwrap();
    assert_eq!(s, 200);
    let id = first["item_id"].as_i64().unwrap();
    let lines = rig.env.events(rig.thread).await.len();
    let (s, again) = c.call("POST", "/internal/button", Some(press("todo-for-you", "  renew the\tdomain "))).await.unwrap();
    assert_eq!((s, again["item_id"].as_i64(), again["existing"].as_bool()), (200, Some(id), Some(true)));
    assert_eq!(rig.env.events(rig.thread).await.len(), lines, "a duplicate press adds no button line");
    let (_, check) = c.call("POST", "/internal/button", Some(press("check-this", "renew the domain"))).await.unwrap();
    assert_ne!(check["item_id"].as_i64(), Some(id), "another verb kind is another item");
    let (_, other) = c.call("POST", "/internal/button", Some(press("todo-for-you", "renew the domain today"))).await.unwrap();
    assert_ne!(other["item_id"].as_i64(), Some(id));

    let topic = json!({"verb": "propose-topic", "text": "Split this out", "data": {"name": "gamma"}});
    let thread = json!({"verb": "propose-thread", "text": "split this out", "data": {"title": "gamma"}});
    let (_, p1) = c.call("POST", "/internal/button", Some(topic.clone())).await.unwrap();
    let (_, p2) = c.call("POST", "/internal/button", Some(thread)).await.unwrap();
    assert_ne!(p1["item_id"], p2["item_id"], "two proposal verbs with the same text are two items");
    let (_, p3) = c.call("POST", "/internal/button", Some(topic)).await.unwrap();
    assert_eq!(p3["item_id"], p1["item_id"]);

    let (s, _) = rig.env.call("POST", &format!("/api/items/{id}/dismiss"), None).await;
    assert_eq!(s, 200);
    let (_, fresh) = c.call("POST", "/internal/button", Some(press("todo-for-you", "renew the domain"))).await.unwrap();
    assert!(fresh["item_id"].as_i64().is_some_and(|n| n != id), "a closed item does not swallow a new one");
    let (_, open) = rig.env.call("GET", "/api/items", None).await;
    let renew = open.as_array().unwrap().iter().filter(|i| i["kind"] == "later" && i["text"] == "renew the domain").count();
    assert_eq!(renew, 1);
}

async fn closed_line(rig: &Rig, pending_id: i64) -> (String, String) {
    sqlx::query_as("SELECT closed_line, closed_by FROM items WHERE pending_id = ? AND state = 'closed'").bind(pending_id).fetch_one(&rig.env.state.pool).await.unwrap()
}

#[tokio::test]
async fn uc_takeover_2_overtaking_denies_a_held_permission_and_closes_its_item() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let payload = json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": {"command": "ls"}, "session_id": "s"}).to_string();
    let run = tokio::spawn(async move { hook::run(&payload, &c).await });
    let id = open_pending_via_db(&rig).await;
    blocking_item(&rig).await;
    let done = nier::services::pending_overtake::overtake_thread(&rig.env.state, rig.thread).await.unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!((done[0].pending_id, done[0].context.clone()), (id, None));
    let out = run.await.unwrap();
    let d = &out["hookSpecificOutput"]["decision"];
    assert_eq!(d["behavior"], "deny");
    assert!(d["message"].as_str().unwrap().starts_with("The person wrote a message instead of answering this form."));
    assert_eq!(d["interrupt"], true);
    assert_eq!(closed_line(&rig, id).await, ("overtaken by your message".to_string(), "person".to_string()));
    let answer: String = sqlx::query_scalar("SELECT answer_json FROM pending WHERE id = ?").bind(id).fetch_one(&rig.env.state.pool).await.unwrap();
    assert_eq!(serde_json::from_str::<Value>(&answer).unwrap(), json!({"overtaken": true}));
    let events = rig.env.wait_events(rig.thread, 1).await;
    assert!(events.iter().any(|e| e["kind"] == "notice" && e["body"]["text"].as_str().unwrap().contains("instead of answering")));
    assert!(nier::services::pending_overtake::overtake_thread(&rig.env.state, rig.thread).await.unwrap().is_empty());
}

#[tokio::test]
async fn uc_takeover_2_overtaking_a_form_denies_the_hook_and_a_late_answer_conflicts() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let questions = json!([{"question": "Pick a color?", "header": "Color", "options": [{"label": "Red"}, {"label": "Blue"}], "multiSelect": false}]);
    let payload = json!({"hook_event_name": "PermissionRequest", "tool_name": "AskUserQuestion", "tool_input": {"questions": questions}, "session_id": "s"}).to_string();
    let run = tokio::spawn(async move { hook::run(&payload, &c).await });
    let id = open_pending_via_db(&rig).await;
    blocking_item(&rig).await;
    let done = nier::services::pending_overtake::overtake_thread(&rig.env.state, rig.thread).await.unwrap();
    assert_eq!(done[0].context, None);
    assert_eq!(run.await.unwrap()["hookSpecificOutput"]["decision"]["behavior"], "deny");
    assert_eq!(closed_line(&rig, id).await.0, "overtaken by your message");
    let late = pending::answer(&rig.env.state, id, AnswerIn { answers: Some([("Pick a color?".to_string(), "Red".to_string())].into()), ..Default::default() }, "s").await;
    assert!(matches!(late, Err(nier::error::ServiceError::Conflict(_))));
}

#[tokio::test]
async fn uc_takeover_3_overtaking_a_button_question_hands_its_text_back_as_context() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let (_, v) = c.call("POST", "/internal/button", Some(json!({"verb": "question", "text": "Which db?"}))).await.unwrap();
    let id = v["pending_id"].as_i64().unwrap();
    let done = nier::services::pending_overtake::overtake_thread(&rig.env.state, rig.thread).await.unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].context.as_deref(), Some(format!("Question #{id} was: \"Which db?\"").as_str()));
    assert_eq!(closed_line(&rig, id).await.0, "overtaken by your message");
}

#[tokio::test]
async fn overtaking_leaves_other_threads_alone() {
    let rig = rig().await;
    let other = rig.env.new_thread("beta").await;
    add_worker(&rig.env, other, 78, "tok-beta").await;
    let c = caller(&rig, "tok-beta");
    tokio::spawn(async move { c.call("POST", "/internal/permission", Some(json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}))).await });
    open_pending_via_db(&rig).await;
    assert!(nier::services::pending_overtake::overtake_thread(&rig.env.state, rig.thread).await.unwrap().is_empty());
    assert_eq!(nier::services::pending_overtake::overtake_thread(&rig.env.state, other).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_overtake_before_the_item_exists_does_not_leave_an_open_item() {
    let rig = rig().await;
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    let id = sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', ?, 1)").bind(rig.thread).bind(payload.to_string()).execute(&rig.env.state.pool).await.unwrap().last_insert_rowid();
    let done = nier::services::pending_overtake::overtake_thread(&rig.env.state, rig.thread).await.unwrap();
    assert_eq!(done.len(), 1);
    pending::mirror_pending(&rig.env.state, rig.thread, id, "permission", &payload).await.unwrap();
    assert_eq!(closed_line(&rig, id).await.0, "overtaken by your message");
    let open: i64 = sqlx::query_scalar("SELECT count(*) FROM items WHERE pending_id = ? AND state = 'open'").bind(id).fetch_one(&rig.env.state.pool).await.unwrap();
    assert_eq!(open, 0);
}

#[tokio::test]
async fn uc_tasks_8_task_add_and_task_update_keep_the_list_for_an_engine_without_task_tools() {
    let rig = rig().await;
    let c = caller(&rig, "tok-alpha");
    let (s, v) = c.call("POST", "/internal/button", Some(json!({"verb": "task-add", "text": "write the report"}))).await.unwrap();
    assert_eq!((s, v["task_id"].as_i64()), (200, Some(1)));
    let (s, _) = c.call("POST", "/internal/button", Some(json!({"verb": "task-update", "text": "done", "data": {"id": 1, "status": "done", "progress": 5}}))).await.unwrap();
    assert_eq!(s, 200);
    let (_, list) = rig.env.call("GET", &format!("/api/threads/{}/tasks", rig.thread), None).await;
    assert_eq!((list[0]["text"].as_str(), list[0]["state"].as_str(), list[0]["progress"].as_i64()), (Some("write the report"), Some("done"), Some(5)));
    let (s, _) = c.call("POST", "/internal/button", Some(json!({"verb": "task-update", "text": "x", "data": {"id": 9, "status": "done"}}))).await.unwrap();
    assert_eq!(s, 400);
}
