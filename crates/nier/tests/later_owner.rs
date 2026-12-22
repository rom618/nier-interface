mod common;
use nier::cli::uclient::{InternalCaller, SocketCaller};
use nier::services::workers::token_hash;
use serde_json::{Value, json};
use sqlx::sqlite::SqlitePoolOptions;
use std::borrow::Cow;
use std::time::Duration;

async fn worker_rig() -> (common::Env, SocketCaller, i64) {
    let env = common::env().await;
    let thread = env.new_thread("alpha").await;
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
    (env, SocketCaller { socket, token: "tok-alpha".into() }, thread)
}

fn item<'a>(list: &'a Value, id: &Value) -> &'a Value {
    list.as_array().unwrap().iter().find(|i| i["id"] == *id).unwrap()
}

#[tokio::test]
async fn uc_todo_9_todo_for_me_is_the_agents_and_never_needs_the_person() {
    let (env, c, _) = worker_rig().await;
    let topic = env.call("GET", "/api/topics", None).await.1[0]["id"].as_i64().unwrap();
    let (s, mine) = c.call("POST", "/internal/button", Some(json!({"verb": "todo-for-me", "text": "La Poste U1: to test with a real message"}))).await.unwrap();
    assert_eq!(s, 200, "{mine}");
    let (_, list) = env.call("GET", "/api/items", None).await;
    let agent = item(&list, &mine["item_id"]);
    assert_eq!((agent["kind"].as_str(), agent["owner"].as_str(), agent["blocking"].as_bool()), (Some("later"), Some("agent"), Some(false)));
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!((topics[0]["open_items"].as_i64(), topics[0]["needs_you"].as_bool()), (Some(0), Some(false)), "an agent's to-do is not an open item for the person");
    sqlx::query("UPDATE items SET created = 1").execute(&env.state.pool).await.unwrap();
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics[0]["needs_you"].as_bool(), Some(false), "an old agent to-do never makes the topic need the person");

    let (_, yours) = c.call("POST", "/internal/button", Some(json!({"verb": "todo-for-you", "text": "La Poste U1: to test with a real message"}))).await.unwrap();
    assert_ne!(yours["item_id"], mine["item_id"], "the same text for the person is another item");
    let (_, list) = env.call("GET", "/api/items", None).await;
    assert_eq!(item(&list, &yours["item_id"])["owner"], "person");
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics[0]["open_items"].as_i64(), Some(1));

    let (_, listed) = c.call("GET", "/internal/items", None).await.unwrap();
    let owners: Vec<(i64, String)> = listed["items"].as_array().unwrap().iter().map(|i| (i["id"].as_i64().unwrap(), i["owner"].as_str().unwrap().to_string())).collect();
    assert_eq!(owners, vec![(mine["item_id"].as_i64().unwrap(), "agent".into()), (yours["item_id"].as_i64().unwrap(), "person".into())]);
    let open = nier::db::topics::open_todo_items(&env.state.pool, topic, 10).await.unwrap();
    assert_eq!(open[0].short, "La Poste U1: to test with a real message (your own to-do)", "the bootstrap tells the worker which items are its own");
    assert_eq!(open[1].short, "La Poste U1: to test with a real message");
}

#[tokio::test]
async fn uc_todo_10_agent_api_items_name_their_owner() {
    let env = common::env().await;
    env.new_thread("alpha").await;
    let key = nier::services::agent_keys::create(&env.state.pool, "w", "write").await.unwrap();
    let auth = format!("Bearer {key}");
    let call = |body: Value| {
        let auth = auth.clone();
        let env = &env;
        async move { env.call_with("POST", "/api/agent/items", Some(body), &[("authorization", auth.as_str())]).await }
    };
    let (s, v) = call(json!({"topic": "alpha", "kind": "later", "text": "x"})).await;
    assert_eq!(s, 400, "the owner is required: {v}");
    let (s, v) = call(json!({"topic": "alpha", "kind": "later", "text": "x", "owner": "robot"})).await;
    assert_eq!(s, 400, "{v}");
    let (s, v) = call(json!({"topic": "alpha", "kind": "later", "text": "finish the U1 test", "owner": "agent"})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["item"]["owner"], "agent", "{v}");
    let (_, v) = call(json!({"topic": "alpha", "kind": "later", "text": "renew the domain", "owner": "person"})).await;
    assert_eq!(v["item"]["owner"], "person", "{v}");
}

#[tokio::test]
async fn uc_todo_11_closed_items_keep_their_line_closer_and_time_for_30_days() {
    let (env, c, _) = worker_rig().await;
    let alpha = env.call("GET", "/api/topics", None).await.1[0]["id"].as_i64().unwrap();
    env.new_thread("beta").await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let beta = topics.as_array().unwrap().iter().find(|t| t["name"] == "beta").unwrap()["id"].as_i64().unwrap();
    let mk = |topic: i64, kind: &str, text: &str| nier::db::items::NewItem { kind: kind.into(), short: text.into(), text: text.into(), topic_id: Some(topic), allow_other: true, ..Default::default() };
    let s = &env.state;
    let done = nier::services::items::create(s, mk(alpha, "later", "renew the domain")).await.unwrap().id;
    let gone = nier::services::items::create(s, mk(alpha, "later", "prune the history")).await.unwrap().id;
    let theirs = nier::services::items::create(s, mk(alpha, "check", "look at the page")).await.unwrap().id;
    let old = nier::services::items::create(s, mk(beta, "later", "an old one")).await.unwrap().id;
    let open = nier::services::items::create(s, mk(beta, "later", "still open")).await.unwrap().id;

    let (st, _) = c.call("POST", "/internal/button", Some(json!({"verb": "item-done", "text": "renewed", "data": {"id": done}}))).await.unwrap();
    assert_eq!(st, 200);
    sqlx::query("UPDATE items SET updated = updated - 10 WHERE id = ?").bind(done).execute(&s.pool).await.unwrap();
    assert_eq!(env.call("POST", &format!("/api/items/{gone}/dismiss"), None).await.0, 200);
    sqlx::query("UPDATE items SET updated = updated - 5 WHERE id = ?").bind(gone).execute(&s.pool).await.unwrap();
    assert_eq!(env.call("POST", &format!("/api/items/{theirs}/answer"), Some(json!({"choice": "done"}))).await.0, 200);
    nier::services::items::send_topic(s, alpha).await.unwrap();
    assert_eq!(env.call("POST", &format!("/api/items/{old}/dismiss"), None).await.0, 200);
    sqlx::query("UPDATE items SET updated = ? WHERE id = ?").bind(nier::db::now_ms() - 31 * 24 * 3600 * 1000).bind(old).execute(&s.pool).await.unwrap();

    let (st, all) = env.call("GET", "/api/items/closed", None).await;
    assert_eq!(st, 200, "{all}");
    let rows: Vec<(i64, &str, &str, &str, i64)> = all.as_array().unwrap().iter().map(|i| (i["id"].as_i64().unwrap(), i["line"].as_str().unwrap(), i["by"].as_str().unwrap(), i["state"].as_str().unwrap(), i["topic_id"].as_i64().unwrap())).collect();
    assert_eq!(
        rows,
        vec![(theirs, "look at the page: done", "person", "closed", alpha), (gone, "dismissed", "person", "dismissed", alpha), (done, "done by the agent: renewed", "agent", "closed", alpha)],
        "newest first, the open item and the one closed 31 days ago left out"
    );
    assert!(all.as_array().unwrap().iter().all(|i| i["at"].as_i64().unwrap() > 0 && i["id"] != open));
    let (_, of_beta) = env.call("GET", &format!("/api/items/closed?topic={beta}"), None).await;
    assert_eq!(of_beta, json!([]));
    let (_, of_alpha) = env.call("GET", &format!("/api/items/closed?topic={alpha}"), None).await;
    assert_eq!(of_alpha.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn the_owner_migration_gives_agent_api_later_items_to_the_agent_and_names_who_closed() {
    let dir = tempfile::tempdir().unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.path().join("old.db")).create_if_missing(true).foreign_keys(true))
        .await
        .unwrap();
    let full = sqlx::migrate!("./migrations");
    let old = sqlx::migrate::Migrator { migrations: Cow::Owned(full.iter().filter(|m| m.version < 33).cloned().collect()), ..sqlx::migrate::Migrator::DEFAULT };
    old.run(&pool).await.unwrap();
    sqlx::query("INSERT INTO topics (name, kind, state, folder, created, updated) VALUES ('alpha', 'area', 'active', '/t/1', 1, 1)").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO threads (topic_id, title, state, depth, created) VALUES (1, 'alpha', 'active', 0, 1)").execute(&pool).await.unwrap();
    let rows = [
        "(1, 'later', 'La Poste U1: to test', 1, NULL, 'open', NULL, NULL, NULL)",
        "(2, 'later', 'button for you', 1, 1, 'open', NULL, NULL, NULL)",
        "(3, 'later', 'imported', 1, NULL, 'open', 'topics/a.md', NULL, NULL)",
        "(4, 'later', 'La Poste card', 1, NULL, 'open', NULL, 'mid-1', NULL)",
        "(5, 'check', 'api check', 1, NULL, 'open', NULL, NULL, NULL)",
        "(6, 'later', 'api closed', 1, NULL, 'closed', NULL, NULL, 'done by the agent: ok')",
        "(7, 'later', 'expired one', 1, 1, 'closed', NULL, NULL, 'expired')",
        "(8, 'proposal', 'accepted', 1, 1, 'closed', NULL, NULL, 'applied: set the kind of radis to area')",
        "(9, 'later', 'dismissed', 1, 1, 'dismissed', NULL, NULL, NULL)",
        "(10, 'later', 'card', 1, NULL, 'closed', NULL, 'mid-2', 'sorted elsewhere')",
    ];
    for r in rows {
        sqlx::query(sqlx::AssertSqlSafe(format!("INSERT INTO items (id, kind, text, topic_id, thread_id, state, source_file, laposte_mid, closed_line, short, created, updated) SELECT column1, column2, column3, column4, column5, column6, column7, column8, column9, column3, 1, 1 FROM (VALUES {r})")))
            .execute(&pool)
            .await
            .unwrap();
    }
    full.run(&pool).await.unwrap();
    let got: Vec<(i64, String, Option<String>)> = sqlx::query_as("SELECT id, owner, closed_by FROM items ORDER BY id").fetch_all(&pool).await.unwrap();
    let want: Vec<(i64, &str, Option<&str>)> = vec![
        (1, "agent", None),
        (2, "person", None),
        (3, "person", None),
        (4, "person", None),
        (5, "person", None),
        (6, "person", Some("agent")),
        (7, "person", Some("nier")),
        (8, "person", Some("person")),
        (9, "person", Some("person")),
        (10, "person", Some("nier")),
    ];
    assert_eq!(got.iter().map(|(i, o, b)| (*i, o.as_str(), b.as_deref())).collect::<Vec<_>>(), want);
    assert!(sqlx::query("UPDATE items SET owner = 'robot' WHERE id = 1").execute(&pool).await.is_err());
}

#[tokio::test]
async fn an_agent_withdraws_its_own_question_but_not_the_users_nor_an_answered_one() {
    let (env, c, thread) = worker_rig().await;
    let topic = env.call("GET", "/api/topics", None).await.1[0]["id"].as_i64().unwrap();
    let pending_id = nier::services::pending::open(&env.state, thread, Some(77), "question", &json!({"text": "Deploy now?"})).await.unwrap();
    nier::services::pending::mirror_pending(&env.state, thread, pending_id, "question", &json!({"text": "Deploy now?"})).await.unwrap();
    let id: i64 = sqlx::query_scalar("SELECT id FROM items WHERE pending_id = ?").bind(pending_id).fetch_one(&env.state.pool).await.unwrap();
    let (st, r) = c.call("POST", "/internal/button", Some(json!({"verb": "item-done", "text": "no longer relevant", "data": {"id": id}}))).await.unwrap();
    assert_eq!(st, 200, "{r}");
    let (_, closed) = env.call("GET", "/api/items/closed", None).await;
    let line = closed.as_array().unwrap().iter().find(|i| i["id"] == id).unwrap();
    assert_eq!((line["line"].as_str(), line["by"].as_str()), (Some("withdrawn by the agent: no longer relevant"), Some("agent")));
    let answered_at: Option<i64> = sqlx::query_scalar("SELECT answered FROM pending WHERE id = ?").bind(pending_id).fetch_one(&env.state.pool).await.unwrap();
    assert!(answered_at.is_some());

    let mk = |text: &str, thread_id: Option<i64>| nier::db::items::NewItem { kind: "question".into(), short: text.into(), text: text.into(), topic_id: Some(topic), thread_id, blocking: true, allow_other: true, ..Default::default() };
    let theirs = nier::services::items::create(&env.state, mk("Which color?", None)).await.unwrap().id;
    let (st, r) = c.call("POST", "/internal/button", Some(json!({"verb": "item-done", "text": "x", "data": {"id": theirs}}))).await.unwrap();
    assert_eq!(st, 400, "{r}");

    let answered = nier::services::items::create(&env.state, mk("Ship it?", Some(thread))).await.unwrap().id;
    nier::db::items::close(&env.state.pool, answered, "yes", false, nier::db::items::By::Person, nier::db::now_ms()).await.unwrap();
    let before: (String, Option<String>) = sqlx::query_as("SELECT state, closed_line FROM items WHERE id = ?").bind(answered).fetch_one(&env.state.pool).await.unwrap();
    let (st, r) = c.call("POST", "/internal/button", Some(json!({"verb": "item-done", "text": "obsolete", "data": {"id": answered}}))).await.unwrap();
    assert_eq!(st, 200, "{r}");
    let after: (String, Option<String>) = sqlx::query_as("SELECT state, closed_line FROM items WHERE id = ?").bind(answered).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn an_agent_withdraws_a_script_that_never_ran_but_not_one_that_ran_or_runs() {
    let (env, c, thread) = worker_rig().await;
    let topic = env.call("GET", "/api/topics", None).await.1[0]["id"].as_i64().unwrap();
    let mk = |cmd: &str| nier::db::items::NewItem { kind: "script".into(), short: "install".into(), text: "install".into(), topic_id: Some(topic), thread_id: Some(thread), blocking: true, cmd: Some(cmd.into()), ..Default::default() };
    let fresh = nier::services::items::create(&env.state, mk("/tmp/fresh.sh")).await.unwrap().id;
    let (st, r) = c.call("POST", "/internal/button", Some(json!({"verb": "item-done", "text": "not needed", "data": {"id": fresh}}))).await.unwrap();
    assert_eq!(st, 200, "{r}");
    let (_, closed) = env.call("GET", "/api/items/closed", None).await;
    let line = closed.as_array().unwrap().iter().find(|i| i["id"] == fresh).unwrap();
    assert_eq!((line["line"].as_str(), line["by"].as_str()), (Some("withdrawn by the agent: not needed"), Some("agent")));
    let state: String = sqlx::query_scalar("SELECT state FROM items WHERE id = ?").bind(fresh).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(state, "closed");

    for (run_state, want) in [("done", "a script that ran is closed by the user"), ("failed", "a script that ran is closed by the user"), ("running", "the script is running")] {
        let id = nier::services::items::create(&env.state, mk("/tmp/other.sh")).await.unwrap().id;
        nier::db::items::set_run(&env.state.pool, id, run_state, None, None, nier::db::now_ms()).await.unwrap();
        let (st, r) = c.call("POST", "/internal/button", Some(json!({"verb": "item-done", "text": "x", "data": {"id": id}}))).await.unwrap();
        assert_eq!(st, if run_state == "running" { 409 } else { 400 }, "{r}");
        assert!(r.to_string().contains(want), "{r}");
        let state: String = sqlx::query_scalar("SELECT state FROM items WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap();
        assert_eq!(state, "open");
    }

    let other = env.new_thread("beta").await;
    let other_topic: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(other).fetch_one(&env.state.pool).await.unwrap();
    let theirs = nier::services::items::create(&env.state, nier::db::items::NewItem { topic_id: Some(other_topic), thread_id: Some(other), ..mk("/tmp/theirs.sh") }).await.unwrap().id;
    let (st, r) = c.call("POST", "/internal/button", Some(json!({"verb": "item-done", "text": "x", "data": {"id": theirs}}))).await.unwrap();
    assert_eq!(st, 400, "{r}");
}
