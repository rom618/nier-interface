mod common;
use nier::cli::uclient::SocketCaller;
use nier::db::items::{NewItem, Owner};
use nier::engine::{EngineEventKind, fake::FakeEngine};
use nier::services::workers::token_hash;
use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::borrow::Cow;
use std::time::Duration;

struct Rig {
    env: common::Env,
    c: SocketCaller,
    thread: i64,
    topic: i64,
}

async fn topic_of(env: &common::Env, thread: i64) -> i64 {
    nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id
}

async fn rig() -> Rig {
    let env = common::env().await;
    let thread = env.new_thread("alpha").await;
    let topic = topic_of(&env, thread).await;
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (77, ?, 'fake', 'nier-77', ?, 'warm', 1, 1)")
        .bind(thread)
        .bind(token_hash("tok-alpha"))
        .execute(&env.state.pool)
        .await
        .unwrap();
    let socket = env.state.config.socket_path.clone();
    let (state, path) = (env.state.clone(), socket.clone());
    tokio::spawn(async move { nier::internal::serve_at(state, &path).await.unwrap() });
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Rig { env, c: SocketCaller { socket, token: "tok-alpha".into() }, thread, topic }
}

impl Rig {
    async fn tool(&self, name: &str, args: Value) -> (bool, String) {
        let out = nier::cli::mcp::call_tool(name, &args, &self.c).await;
        (out["isError"] == false, out["content"][0]["text"].as_str().unwrap().to_string())
    }

    async fn ok(&self, name: &str, args: Value) -> String {
        let (ok, text) = self.tool(name, args).await;
        assert!(ok, "{name}: {text}");
        text
    }

    async fn refused(&self, name: &str, args: Value, why: &str) {
        let before = self.snapshot().await;
        let (ok, text) = self.tool(name, args.clone()).await;
        assert!(!ok && text.contains(why), "{name} {args}: {text}");
        assert_eq!(self.snapshot().await, before, "a refusal writes nothing: {args}");
    }

    async fn add(&self, text: &str, after: &[i64]) -> i64 {
        let answer = self.ok("task_add", json!({"text": text, "after": after})).await;
        answer.trim_start_matches('#').split(' ').next().unwrap().parse().unwrap()
    }

    async fn snapshot(&self) -> Vec<(i64, String, Option<String>, Option<String>)> {
        sqlx::query_as("SELECT id, state, task_state, (SELECT group_concat(after_id) FROM item_links WHERE item_id = items.id) FROM items ORDER BY id").fetch_all(&self.env.state.pool).await.unwrap()
    }

    async fn view(&self, id: i64) -> Value {
        let (_, list) = self.env.call("GET", "/api/items?all=true", None).await;
        list.as_array().unwrap().iter().find(|i| i["id"] == id).unwrap().clone()
    }

    async fn item(&self, kind: &str, topic: i64, text: &str, owner: Owner) -> i64 {
        let n = NewItem { kind: kind.into(), short: text.into(), text: text.into(), topic_id: Some(topic), allow_other: true, owner, ..Default::default() };
        nier::services::items::create(&self.env.state, n).await.unwrap().id
    }
}

#[tokio::test]
async fn uc_roadmap_1_a_task_is_added_after_others_and_finishing_says_what_can_start() {
    let r = rig().await;
    let a = r.add("measure", &[]).await;
    assert_eq!(r.ok("task_add", json!({"text": "build", "after": [a]})).await, format!("#{} added, after #{a} (locked)", a + 1));
    let b = a + 1;
    let question = r.item("question", r.topic, "which colour", Owner::Person).await;
    let c = r.ok("task_add", json!({"text": "paint", "after": [question]})).await;
    assert_eq!(c, format!("#{} added, after #{question} (waits for the user)", question + 1));
    assert_eq!(r.ok("task_set", json!({"id": a, "state": "run", "progress": 2, "note": "on branch x"})).await, format!("#{a} running."));
    let listed = r.ok("task_list", json!({})).await;
    assert!(listed.contains(&format!("#{a} [run 2/5] measure; note: on branch x")) && listed.contains(&format!("#{b} [locked] build; after #{a}")), "{listed}");
    assert_eq!(r.ok("task_set", json!({"id": a, "state": "done"})).await, format!("#{a} done. Can start now: #{b}"));
    let view = r.view(b).await;
    assert_eq!((view["after"].clone(), view["task_state"].as_str(), view["origin"].as_str()), (json!([a]), Some("todo"), Some("task")));
    let done = r.view(a).await;
    assert_eq!((done["state"].as_str(), done["progress"].as_i64(), done["task_note"].as_str()), (Some("closed"), Some(2), Some("on branch x")));
    let (_, tasks) = r.env.call("GET", &format!("/api/threads/{}/tasks", r.thread), None).await;
    assert_eq!(tasks[0], json!({"id": a.to_string(), "text": "measure", "state": "done", "progress": 2, "note": "on branch x"}));
}

#[tokio::test]
async fn uc_roadmap_2_a_date_is_set_listed_and_cleared() {
    let r = rig().await;
    let added = r.ok("task_add", json!({"text": "renew", "after": [], "from": "2027-01-05"})).await;
    assert!(added.ends_with("added, from 2027-01-05 09:00"), "{added}");
    let id: i64 = added[1..].split(' ').next().unwrap().parse().unwrap();
    assert!(r.ok("task_list", json!({})).await.contains("[locked] renew; from 2027-01-05 09:00"));
    r.ok("task_set", json!({"id": id, "from": null})).await;
    assert!(r.view(id).await["wait"].is_null());
    r.refused("task_set", json!({"id": id, "from": "soon"}), "not_before must be").await;
}

#[tokio::test]
async fn uc_roadmap_6_a_write_that_breaks_the_order_is_refused_with_the_fix() {
    let r = rig().await;
    let a = r.add("a", &[]).await;
    let b = r.add("b", &[a]).await;
    r.refused("task_add", json!({"text": "c", "after": [999]}), "item 999 does not exist").await;
    r.refused("task_add", json!({"text": "c", "after": [a], "state": "run"}), "cannot start").await;
    r.refused("task_set", json!({"id": a, "after": [b]}), "already waits for this one").await;
    r.refused("task_set", json!({"id": a, "after": [a]}), "cannot wait for itself").await;
    r.refused("task_set", json!({"id": b, "state": "run"}), &format!("#{b} cannot start: #{a} still open")).await;
    r.refused("task_set", json!({"id": b, "state": "done"}), "cannot finish").await;
    r.refused("task_set", json!({"id": a, "state": "dropped"}), &format!("#{b} come after #{a}")).await;
    r.refused("task_set", json!({"id": 999, "state": "done"}), "no task #999 in this topic").await;
    r.ok("task_set", json!({"id": b, "after": [], "state": "run"})).await;
    r.ok("task_set", json!({"id": a, "state": "dropped"})).await;
}

#[tokio::test]
async fn uc_roadmap_6_replacing_after_keeps_what_is_finished() {
    let r = rig().await;
    let a = r.add("a", &[]).await;
    let b = r.add("b", &[]).await;
    let c = r.add("c", &[a]).await;
    r.ok("task_set", json!({"id": a, "state": "done"})).await;
    r.ok("task_set", json!({"id": c, "after": [b]})).await;
    assert_eq!(r.view(c).await["after"], json!([a, b]));
    assert_eq!(r.view(c).await["wait"]["text"], format!("after #{b}"));
    let d = r.add("d", &[b, c]).await;
    assert_eq!(r.view(d).await["wait"]["text"], format!("after #{b}, #{c}"));
}

#[tokio::test]
async fn uc_roadmap_7_a_task_without_after_is_refused_but_the_older_verbs_are_not() {
    let r = rig().await;
    r.refused("task_add", json!({"text": "a"}), "after is required").await;
    let (status, v) = nier::cli::uclient::InternalCaller::call(&r.c, "POST", "/internal/button", Some(json!({"verb": "task-add", "text": "old way"}))).await.unwrap();
    assert_eq!(status, 200, "{v}");
    let id = v["task_id"].as_i64().unwrap();
    let (status, v) = nier::cli::uclient::InternalCaller::call(&r.c, "POST", "/internal/button", Some(json!({"verb": "task-update", "text": "x", "data": {"id": id, "status": "done"}}))).await.unwrap();
    assert_eq!(status, 200, "{v}");
    assert_eq!(r.view(id).await["state"], "closed");
}

#[tokio::test]
async fn uc_roadmap_8_finished_checklist_tasks_stay_out_of_closed() {
    let r = rig().await;
    let task = r.add("from the list", &[]).await;
    let kept = r.item("later", r.topic, "kept to-do", Owner::Agent).await;
    r.ok("task_set", json!({"id": task, "state": "done"})).await;
    r.ok("task_set", json!({"id": kept, "state": "done"})).await;
    let (_, closed) = r.env.call("GET", "/api/items/closed", None).await;
    let ids: Vec<i64> = closed.as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, [kept]);
}

#[tokio::test]
async fn uc_roadmap_11_a_task_may_come_after_another_topics_item_but_only_changes_its_own() {
    let r = rig().await;
    let other = topic_of(&r.env, r.env.new_thread("beta").await).await;
    let far = r.item("later", other, "far", Owner::Agent).await;
    let here = r.add("here", &[far]).await;
    r.refused("task_set", json!({"id": far, "state": "done"}), "in this topic").await;
    sqlx::query("UPDATE topics SET private = 1 WHERE id = ?").bind(other).execute(&r.env.state.pool).await.unwrap();
    r.refused("task_add", json!({"text": "x", "after": [far]}), "does not exist").await;
    assert_eq!(r.view(here).await["after"], json!([far]));
}

fn feed(engine: &FakeEngine, name: &str, id: &str, tool: &str, input: Value, result: &str) {
    engine.push(name, EngineEventKind::ToolCall { id: id.into(), name: tool.into(), input });
    engine.push(name, EngineEventKind::ToolResult { tool_use_id: id.into(), content: result.into(), is_error: false });
}

async fn wait_for(env: &common::Env, sql: &'static str, want: i64) {
    let mut got = 0;
    for _ in 0..200 {
        got = sqlx::query_scalar(sql).fetch_one(&env.state.pool).await.unwrap();
        if got == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(got, want, "{sql}");
}

#[tokio::test]
async fn uc_roadmap_3_the_native_task_tools_give_their_links() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    for (call, id, subject) in [("c1", "1", "a"), ("c2", "2", "b"), ("c3", "3", "c")] {
        feed(&env.engine, "nier-1", call, "TaskCreate", json!({"subject": subject}), &format!("Task #{id} created successfully: {subject}"));
    }
    feed(&env.engine, "nier-1", "u1", "TaskUpdate", json!({"taskId": "2", "addBlockedBy": ["1"], "addBlocks": ["3"]}), "Updated task #2 blockedBy");
    wait_for(&env, "SELECT count(*) FROM item_links", 2).await;
    let links: Vec<(String, String)> = sqlx::query_as("SELECT i.text, b.text FROM item_links l JOIN items i ON i.id = l.item_id JOIN items b ON b.id = l.after_id ORDER BY i.id").fetch_all(&env.state.pool).await.unwrap();
    assert_eq!(links, [("b".into(), "a".into()), ("c".into(), "b".into())]);
    feed(&env.engine, "nier-1", "u2", "TaskUpdate", json!({"taskId": "1", "addBlockedBy": ["3"]}), "Updated task #1 blockedBy");
    feed(&env.engine, "nier-1", "u3", "TaskUpdate", json!({"taskId": "2", "status": "completed"}), "Updated task #2 status");
    wait_for(&env, "SELECT count(*) FROM items WHERE state = 'closed'", 1).await;
    wait_for(&env, "SELECT count(*) FROM item_links", 2).await;
}

#[tokio::test]
async fn a_rewind_drops_the_tasks_made_after_the_point() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "first"}))).await;
    env.wait_events(t, 2).await;
    feed(&env.engine, "nier-1", "c1", "TaskCreate", json!({"subject": "early"}), "Task #1 created successfully: early");
    wait_for(&env, "SELECT count(*) FROM items", 1).await;
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.settle(t).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "second"}))).await;
    env.wait_sent("nier-1", 3).await;
    feed(&env.engine, "nier-1", "c2", "TaskCreate", json!({"subject": "late"}), "Task #2 created successfully: late");
    wait_for(&env, "SELECT count(*) FROM items", 2).await;
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.settle(t).await;
    let second = env.events(t).await.iter().find(|e| e["body"]["text"] == "second").unwrap()["id"].as_i64().unwrap();
    env.idle(t).await;
    let mut status = 409;
    for _ in 0..200 {
        status = env.call("POST", &format!("/api/threads/{t}/rewind"), Some(json!({"event_id": second, "dry_run": false}))).await.0.as_u16();
        if status != 409 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(status, 200);
    let (_, tasks) = env.call("GET", &format!("/api/threads/{t}/tasks"), None).await;
    assert_eq!(tasks.as_array().unwrap().iter().map(|x| x["text"].as_str().unwrap()).collect::<Vec<_>>(), ["early"]);
}

#[tokio::test]
async fn the_bootstrap_lists_the_open_tasks_apart_from_the_open_items() {
    let r = rig().await;
    let a = r.add("fix paste", &[]).await;
    let person = r.item("later", r.topic, "buy a disk", Owner::Person).await;
    let topic = nier::db::topics::get_topic(&r.env.state.pool, r.topic).await.unwrap().unwrap();
    let block = nier::services::topics::topic_block(&r.env.state, &topic, r.thread, "claude-code").await.unwrap();
    assert_eq!(block.tasks, nier::services::bootstrap::TaskTool::Graph);
    assert_eq!((block.open_items.iter().map(|(id, _)| *id).collect::<Vec<_>>(), block.open_total), (vec![person], 1));
    assert_eq!(block.task_lines, [format!("#{a} [ready] fix paste")]);
}

#[tokio::test]
async fn uc_roadmap_12_the_migration_turns_tasks_and_waits_into_items_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let options = SqliteConnectOptions::new().filename(dir.path().join("old.db")).create_if_missing(true).foreign_keys(true);
    let pool = SqlitePoolOptions::new().max_connections(1).connect_with(options).await.unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 48).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    for sql in [
        "INSERT INTO topics (id, name, kind, state, folder, created, updated) VALUES (1, 'a', 'task', 'active', '/t/1', 1, 1)",
        "INSERT INTO threads (id, topic_id, title, state, depth, created, engine) VALUES (5, 1, 't', 'active', 0, 1, 'claude-code')",
        "INSERT INTO events (id, thread_id, seq, ts, kind, role, body_json) VALUES (9, 5, 1, 1, 'tool_call', 'assistant', '{\"id\": \"c1\", \"name\": \"TaskCreate\"}')",
        "INSERT INTO items (id, kind, text, short, topic_id, owner, created, updated) VALUES (30, 'later', 'first', 'first', 1, 'agent', 1, 1)",
        "INSERT INTO items (id, kind, text, short, topic_id, owner, after_item, created, updated) VALUES (31, 'later', 'second', 'second', 1, 'agent', 30, 1, 1)",
        "INSERT INTO thread_tasks (thread_id, num, text, state, progress, note, created_by, created, updated, done_at) VALUES (5, 1, 'done one' || char(10) || 'more', 'done', 5, 'n', 'c1', 10, 20, 15)",
        "INSERT INTO thread_tasks (thread_id, num, text, state, created, updated) VALUES (5, 2, 'gone', 'removed', 11, 11)",
        "INSERT INTO thread_tasks (thread_id, num, text, state, progress, created, updated) VALUES (5, 3, 'running', 'run', 2, 12, 13)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    full.run(&pool).await.unwrap();
    type Row = (i64, String, String, String, Option<String>, Option<i64>, Option<i64>, i64, i64);
    let rows: Vec<Row> = sqlx::query_as("SELECT id, short, state, origin, task_state, progress, event_id, created, updated FROM items WHERE thread_id = 5 ORDER BY id").fetch_all(&pool).await.unwrap();
    assert_eq!(rows, [(32, "done one".into(), "closed".into(), "task".into(), Some("todo".into()), Some(5), Some(9), 10, 15), (33, "running".into(), "open".into(), "task".into(), Some("run".into()), Some(2), None, 12, 13)]);
    let links: Vec<(i64, i64)> = sqlx::query_as("SELECT item_id, after_id FROM item_links").fetch_all(&pool).await.unwrap();
    assert_eq!(links, [(31, 30)]);
    let map: Vec<(i64, i64, i64)> = sqlx::query_as("SELECT thread_id, num, item_id FROM thread_task_items ORDER BY num").fetch_all(&pool).await.unwrap();
    assert_eq!(map, [(5, 1, 32), (5, 3, 33)]);
    sqlx::query("INSERT INTO items (kind, text, short, created, updated) VALUES ('later', 'next', 'next', 1, 1)").execute(&pool).await.unwrap();
    let next: i64 = sqlx::query_scalar("SELECT max(id) FROM items").fetch_one(&pool).await.unwrap();
    assert_eq!(next, 34);
}
