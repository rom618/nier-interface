mod common;
use nier::cli::uclient::{InternalCaller, SocketCaller};
use nier::config::Config;
use nier::db::items::{self as iq, By, NewItem, Owner};
use nier::db::item_wake::set_wait;
use nier::services::topic_export::{self, ExportOpts};
use nier::services::topic_import::{self, ImportOpts};
use nier::services::workers::token_hash;
use nier::services::item_alarm::tick;
use nier::services::usage::Limits;
use serde_json::{Value, json};
use std::time::Duration;

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;

async fn agent_todo(env: &common::Env, topic: i64, thread: Option<i64>, text: &str) -> i64 {
    let n = NewItem { kind: "later".into(), short: text.into(), text: text.into(), topic_id: Some(topic), thread_id: thread, allow_other: true, owner: Owner::Agent, ..Default::default() };
    nier::services::items::create(&env.state, n).await.unwrap().id
}

async fn topic_of(env: &common::Env, thread: i64) -> i64 {
    nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id
}

struct Rig {
    env: common::Env,
    c: SocketCaller,
    thread: i64,
    topic: i64,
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
    async fn press(&self, verb: &str, text: &str, data: Value) -> (u16, Value) {
        self.c.call("POST", "/internal/button", Some(json!({"verb": verb, "text": text, "data": data}))).await.unwrap()
    }

    async fn mine(&self, text: &str, data: Value) -> i64 {
        let (status, v) = self.press("todo-for-me", text, data).await;
        assert_eq!(status, 200, "{v}");
        v["item_id"].as_i64().unwrap()
    }

    async fn waits(&self) -> Vec<(i64, Option<i64>, Option<i64>)> {
        sqlx::query_as("SELECT id, not_before, (SELECT min(after_id) FROM item_links WHERE item_id = items.id) FROM items ORDER BY id").fetch_all(&self.env.state.pool).await.unwrap()
    }
}

async fn row(pool: &sqlx::SqlitePool, short: &str) -> (i64, Option<i64>, Option<i64>, Option<i64>) {
    sqlx::query_as("SELECT id, not_before, (SELECT min(after_id) FROM item_links WHERE item_id = items.id), woken_at FROM items WHERE short = ?").bind(short).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn an_imported_topic_keeps_its_waits_and_drops_links_that_stayed_behind() {
    let env = common::env_with(|c| c.http_addr = "127.0.0.1:1".into()).await;
    let alpha = topic_of(&env, env.new_thread("alpha").await).await;
    let beta = topic_of(&env, env.new_thread("beta").await).await;
    let outside = agent_todo(&env, beta, None, "outside").await;
    let first = agent_todo(&env, alpha, None, "first").await;
    let dangling = agent_todo(&env, alpha, None, "dangling").await;
    let last = agent_todo(&env, alpha, None, "last").await;
    let pool = &env.state.pool;
    assert!(set_wait(pool, first, Some(500), &[last], 1).await.unwrap(), "a link to a higher id");
    assert!(set_wait(pool, dangling, None, &[outside], 1).await.unwrap());
    sqlx::query("UPDATE items SET woken_at = 7 WHERE id = ?").bind(first).execute(pool).await.unwrap();

    let out_dir = tempfile::tempdir().unwrap();
    let bundle = out_dir.path().join("bundle.tar");
    let opts = ExportOpts { topics: vec![alpha], out: bundle.clone(), force: false, with_scratch: false, home: env.dir.path().to_path_buf() };
    topic_export::run(&env.state.config, &opts).await.unwrap();

    let tdir = tempfile::tempdir().unwrap();
    let mut tcfg = Config::for_dir(tdir.path());
    tcfg.http_addr = "127.0.0.1:1".into();
    let tpool = nier::db::connect(&tcfg.db_path).await.unwrap();
    for sql in ["INSERT INTO topics (id, name, kind, state, folder, created, updated) VALUES (9, 'here', 'task', 'active', '/e/9', 1, 1)", "INSERT INTO items (id, kind, text, short, topic_id, created, updated) VALUES (40, 'later', 'mine', 'mine', 9, 1, 1)"] {
        sqlx::query(sql).execute(&tpool).await.unwrap();
    }
    topic_import::run(&tcfg, &ImportOpts { bundle, dry_run: false, home: tdir.path().to_path_buf() }).await.unwrap();

    let new_last = row(&tpool, "last").await.0;
    let got = row(&tpool, "first").await;
    assert!(new_last > 40);
    assert_eq!((got.1, got.2, got.3), (Some(500), Some(new_last), None));
    assert_eq!(row(&tpool, "dangling").await.2, None);
}

#[tokio::test]
async fn a_wait_that_cannot_work_is_refused_and_writes_nothing() {
    let r = rig().await;
    let a = r.mine("a", json!({})).await;
    let b = r.mine("b", json!({"after_item": a})).await;
    let c = r.mine("c", json!({"after_item": b})).await;
    let done = r.mine("done", json!({})).await;
    assert_eq!(r.press("item-done", "shipped", json!({"id": done})).await.0, 200);
    let (_, theirs) = r.press("todo-for-you", "remind me", json!({})).await;
    let theirs = theirs["item_id"].as_i64().unwrap();
    let beta = topic_of(&r.env, r.env.new_thread("beta").await).await;
    let far = agent_todo(&r.env, beta, None, "far").await;
    sqlx::query("UPDATE topics SET private = 1 WHERE id = ?").bind(beta).execute(&r.env.state.pool).await.unwrap();
    let before = r.waits().await;

    let refused = [
        (json!({"id": a, "after_item": c}), format!("item {c} already waits for this one")),
        (json!({"id": a, "after_item": b}), format!("item {b} already waits for this one")),
        (json!({"id": a, "after_item": a}), format!("item {a} cannot wait for itself")),
        (json!({"id": a, "after_item": 9999}), "item 9999 does not exist".to_string()),
        (json!({"id": a, "after_item": far}), format!("item {far} does not exist")),
        (json!({"id": a, "after_item": done}), format!("item {done} is already closed: drop after_item")),
        (json!({"id": a, "not_before": "2026-02-31"}), "not_before must be".to_string()),
        (json!({"id": a, "not_before": "2090-01-01"}), "more than 2 years ahead".to_string()),
        (json!({"id": theirs, "not_before": "2027-01-05"}), "can wait".to_string()),
        (json!({"id": far, "not_before": "2027-01-05"}), "no such item in this topic".to_string()),
        (json!({"id": done, "not_before": "2027-01-05"}), "can wait".to_string()),
    ];
    for (data, why) in refused {
        let (status, v) = r.press("todo-wait", "later", data.clone()).await;
        assert_eq!(status, 400, "{data}: {v}");
        assert!(v["error"].as_str().unwrap().contains(&why), "{data}: {v}");
    }
    let (status, v) = r.press("todo-for-me", "new one", json!({"after_item": done})).await;
    assert_eq!(status, 400, "{v}");
    assert_eq!(r.waits().await, before, "nothing was written or created");
}

#[tokio::test]
async fn todo_for_me_and_todo_wait_set_and_clear_the_wait() {
    let r = rig().await;
    let a = r.mine("a", json!({})).await;
    let (status, v) = r.press("todo-for-me", "b", json!({"after_item": a})).await;
    assert_eq!((status, v["wait"].as_str()), (200, Some(format!("after #{a}").as_str())), "{v}");
    let b = v["item_id"].as_i64().unwrap();
    let (_, v) = r.press("todo-for-me", "b", json!({"not_before": "2027-01-05"})).await;
    assert_eq!((v["existing"].as_bool(), v["item_id"].as_i64()), (Some(true), Some(b)), "{v}");
    assert_eq!(v["wait"], format!("from 2027-01-05 09:00 and after #{a}"));
    let (_, v) = r.press("todo-wait", "when a is done", json!({"id": b, "not_before": null})).await;
    assert_eq!(v["wait"], format!("after #{a}"), "{v}");
    let (_, v) = r.press("todo-wait", "no wait", json!({"id": b, "after_item": null})).await;
    assert_eq!((v["shown"].as_bool(), v["wait"].is_null()), (Some(true), true), "{v}");
    assert_eq!(r.waits().await[1], (b, None, None));
    let events = r.env.events(r.thread).await;
    assert_eq!(events.iter().filter(|e| e["body"]["verb"] == "todo-wait" && e["body"]["item_id"] == b).count(), 2);
}

#[tokio::test]
async fn the_bootstrap_and_topic_items_mark_due_to_dos_and_list_them_first() {
    let r = rig().await;
    let plain = r.mine("plain", json!({})).await;
    let waiting = r.mine("waiting", json!({"after_item": plain})).await;
    let dated = r.mine("dated", json!({"not_before": "2027-01-05 09:00"})).await;
    let due = r.mine("due", json!({"not_before": "2020-01-05"})).await;
    let marks = nier::services::item_wait::todo_marks(&r.env.state, r.topic, 10, &[]).await.unwrap();
    let want = vec![
        (due, "due (your own to-do, due)".to_string()),
        (plain, "plain (your own to-do)".to_string()),
        (waiting, format!("waiting (your own to-do, after #{plain})")),
        (dated, "dated (your own to-do, from 2027-01-05 09:00)".to_string()),
    ];
    assert_eq!(marks, want);
    assert_eq!(nier::services::item_wait::todo_marks(&r.env.state, r.topic, 1, &[]).await.unwrap(), want[..1], "a due one is never cut off by the limit");

    let listed = nier::cli::mcp::call_tool("topic_items", &json!({}), &r.c).await;
    let text = listed["content"][0]["text"].as_str().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("#{due} [later, yours, due] due"), "{text}");
    assert_eq!(lines[2], format!("#{waiting} [later, yours, after #{plain}] waiting"), "{text}");
}

#[tokio::test]
async fn the_item_list_says_what_an_agent_to_do_waits_for() {
    let r = rig().await;
    let first = r.mine("first", json!({})).await;
    let waiting = r.mine("waiting", json!({"after_item": first})).await;
    let due = r.mine("due", json!({"not_before": "2020-01-05"})).await;
    let (_, list) = r.env.call("GET", "/api/items", None).await;
    let wait = |id: i64| list.as_array().unwrap().iter().find(|i| i["id"] == id).unwrap()["wait"].clone();
    assert!(wait(first).is_null());
    assert_eq!(wait(waiting), json!({"not_before": null, "after_item": first, "due": false, "text": format!("after #{first}")}));
    assert_eq!((wait(due)["due"].as_bool(), wait(due)["text"].as_str()), (Some(true), Some("due")));
}

#[tokio::test]
async fn the_agent_api_creates_updates_and_undoes_waits() {
    let env = common::env().await;
    env.new_thread("alpha").await;
    let key = nier::services::agent_keys::create(&env.state.pool, "w", "write").await.unwrap();
    let auth = format!("Bearer {key}");
    let post = |path: String, body: Value| {
        let (auth, env) = (auth.clone(), &env);
        async move { env.call_with("POST", &path, Some(body), &[("authorization", auth.as_str())]).await }
    };
    let items = "/api/agent/items".to_string();
    let count = || async { sqlx::query_scalar::<_, i64>("SELECT count(*) FROM items").fetch_one(&env.state.pool).await.unwrap() };
    let (_, first) = post(items.clone(), json!({"topic": "alpha", "kind": "later", "text": "first", "owner": "agent"})).await;
    let first = first["item"]["id"].as_i64().unwrap();

    let (s, v) = post(items.clone(), json!({"topic": "alpha", "kind": "later", "text": "theirs", "owner": "person", "after_item": first})).await;
    assert_eq!(s, 400, "{v}");
    let second = json!({"topic": "alpha", "kind": "later", "text": "second", "owner": "agent", "after_item": first, "not_before": "2020-01-05"});
    let mut dry = second.clone();
    dry["dry_run"] = json!(true);
    let (s, v) = post(items.clone(), dry).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["plan"][0].as_str().unwrap().ends_with(&format!("(wait: from 2020-01-05 09:00 and after #{first})")), "{v}");
    assert_eq!(count().await, 1, "a dry run writes nothing");

    let (s, made) = post(items.clone(), second).await;
    assert_eq!(s, 200, "{made}");
    let id = made["item"]["id"].as_i64().unwrap();
    assert_eq!((made["item"]["after_item"].as_i64(), made["item"]["due"].as_bool()), (Some(first), Some(false)), "{made}");
    assert!(made["item"]["not_before"].is_i64());

    let update = format!("/api/agent/items/{id}/update");
    let (s, v) = post(update.clone(), json!({"after_item": null, "dry_run": true})).await;
    assert_eq!((s.as_u16(), v["item"]["after_item"].as_i64()), (200, Some(first)), "{v}");
    let (s, changed) = post(update.clone(), json!({"after_item": null})).await;
    assert_eq!(s, 200, "{changed}");
    assert_eq!((changed["item"]["after_item"].is_null(), changed["item"]["due"].as_bool()), (true, Some(true)), "an absent date is kept: {changed}");
    assert!(changed["item"]["not_before"].is_i64());
    let (_, v) = post(update.clone(), json!({"not_before": "2020-01-05"})).await;
    assert_eq!(v["changed"], false, "{v}");

    let (s, v) = post(format!("/api/agent/undo/{}", changed["id"]), json!({"dry_run": false})).await;
    assert_eq!(s, 200, "{v}");
    let after: Option<i64> = sqlx::query_scalar("SELECT after_id FROM item_links WHERE item_id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(after, Some(first));

    let (_, theirs) = post(items.clone(), json!({"topic": "alpha", "kind": "later", "text": "theirs", "owner": "person"})).await;
    let (s, v) = post(format!("/api/agent/items/{}/update", theirs["item"]["id"]), json!({"not_before": "2027-01-05"})).await;
    assert_eq!(s, 400, "{v}");
}

fn later() -> i64 {
    nier::db::now_ms() + HOUR
}

fn utc_date(ms: i64) -> String {
    let t = time::OffsetDateTime::from_unix_timestamp(ms / 1000).unwrap();
    format!("{}-{:02}-{:02}T{:02}:{:02}Z", t.year(), u8::from(t.month()), t.day(), t.hour(), t.minute())
}

async fn reminders(env: &common::Env, thread: i64) -> Vec<String> {
    env.events(thread).await.iter().filter_map(|e| e["body"]["text"].as_str()).filter(|t| t.starts_with("Reminder from Nier: ")).map(str::to_string).collect()
}

async fn due_todo(env: &common::Env, name: &str) -> (i64, i64, i64) {
    let thread = env.new_thread(name).await;
    let topic = topic_of(env, thread).await;
    let id = agent_todo(env, topic, Some(thread), &format!("{name} job")).await;
    set_wait(&env.state.pool, id, Some(1000), &[], 1).await.unwrap();
    (thread, topic, id)
}

async fn woken(env: &common::Env, id: i64) -> Option<i64> {
    sqlx::query_scalar("SELECT woken_at FROM items WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap()
}

async fn sql(env: &common::Env, text: String) {
    sqlx::query(sqlx::AssertSqlSafe(text)).execute(&env.state.pool).await.unwrap();
}

#[tokio::test]
async fn a_dated_to_do_wakes_its_agent_once_when_the_date_passes() {
    let r = rig().await;
    let start = later();
    let id = r.mine("renew it", json!({"not_before": utc_date(start + 2 * DAY)})).await;
    sql(&r.env, "DELETE FROM workers".into()).await;
    assert_eq!(tick(&r.env.state, start).await.unwrap(), 0, "not due yet");
    assert_eq!(tick(&r.env.state, start + 3 * DAY).await.unwrap(), 1);
    assert_eq!(woken(&r.env, id).await, Some(start + 3 * DAY));
    r.env.idle(r.thread).await;
    assert_eq!(tick(&r.env.state, start + 4 * DAY).await.unwrap(), 0, "never twice");
    let got = reminders(&r.env, r.thread).await;
    assert_eq!(got.len(), 1);
    assert!(got[0].contains(&format!("#{id} renew it (its date, ")), "{}", got[0]);
}

#[tokio::test]
async fn a_chain_across_conversations_wakes_one_link_at_a_time() {
    let env = common::env().await;
    let thread = env.new_thread("alpha").await;
    let topic = topic_of(&env, thread).await;
    let a = agent_todo(&env, topic, None, "a").await;
    let b = agent_todo(&env, topic, None, "b").await;
    let c = agent_todo(&env, topic, None, "c").await;
    set_wait(&env.state.pool, b, None, &[a], 1).await.unwrap();
    set_wait(&env.state.pool, c, None, &[b], 1).await.unwrap();
    let now = later();
    assert_eq!(tick(&env.state, now).await.unwrap(), 0);
    for (done, wakes) in [(a, b), (b, c)] {
        iq::close(&env.state.pool, done, "finished", false, By::Agent, now).await.unwrap();
        env.idle(thread).await;
        assert_eq!(tick(&env.state, now).await.unwrap(), 1);
        assert!(woken(&env, wakes).await.is_some());
        env.idle(thread).await;
    }
    let got = reminders(&env, thread).await;
    assert_eq!(got.len(), 2);
    assert!(got[0].contains(&format!("#{b} b (item #{a} \"a\" was closed: finished)")) && !got[0].contains(&format!("#{c} ")), "{}", got[0]);
    assert!(got[1].contains(&format!("#{c} c (item #{b} \"b\" was closed: finished)")), "{}", got[1]);
}

#[tokio::test]
async fn a_chain_inside_one_conversation_never_wakes_its_agent() {
    let env = common::env().await;
    let thread = env.new_thread("alpha").await;
    let topic = topic_of(&env, thread).await;
    let a = agent_todo(&env, topic, Some(thread), "a").await;
    let b = agent_todo(&env, topic, Some(thread), "b").await;
    set_wait(&env.state.pool, b, None, &[a], 1).await.unwrap();
    iq::close(&env.state.pool, a, "finished", false, By::Agent, later()).await.unwrap();
    env.idle(thread).await;
    assert_eq!(tick(&env.state, later()).await.unwrap(), 0);
    assert_eq!(woken(&env, b).await, None);
    let (_, list) = env.call("GET", "/api/items", None).await;
    let item = list.as_array().unwrap().iter().find(|i| i["id"] == b).unwrap();
    assert_eq!(item["wait"]["text"], "due");
}

#[tokio::test]
async fn an_answered_question_a_dismissed_item_and_a_script_that_ran_are_over() {
    let env = common::env().await;
    let thread = env.new_thread("alpha").await;
    let topic = topic_of(&env, thread).await;
    let mut links = Vec::new();
    for (kind, name) in [("question", "which one"), ("later", "drop me"), ("script", "run me")] {
        let n = NewItem { kind: kind.into(), short: name.into(), text: name.into(), topic_id: Some(topic), allow_other: true, ..Default::default() };
        let before = nier::services::items::create(&env.state, n).await.unwrap().id;
        let after = agent_todo(&env, topic, Some(thread), &format!("after {name}")).await;
        set_wait(&env.state.pool, after, None, &[before], 1).await.unwrap();
        links.push(before);
    }
    let now = later();
    assert_eq!(tick(&env.state, now).await.unwrap(), 0);
    iq::close(&env.state.pool, links[0], "which one: this", false, By::Person, now).await.unwrap();
    assert_eq!(env.call("POST", &format!("/api/items/{}/dismiss", links[1]), None).await.0, 200);
    iq::set_run(&env.state.pool, links[2], "done", Some(3), None, now).await.unwrap();
    env.idle(thread).await;
    assert_eq!(tick(&env.state, now).await.unwrap(), 1);
    let got = reminders(&env, thread).await;
    for want in ["3 of your own to-dos are due", "\"which one\" was closed: which one: this", "\"drop me\" was dismissed", "\"run me\" ran and answered exit code 3"] {
        assert!(got[0].contains(want), "{want}: {}", got[0]);
    }
}

#[tokio::test]
async fn a_date_and_an_item_must_both_be_met() {
    let env = common::env().await;
    let thread = env.new_thread("alpha").await;
    let topic = topic_of(&env, thread).await;
    let first = agent_todo(&env, topic, Some(thread), "first").await;
    let second = agent_todo(&env, topic, Some(thread), "second").await;
    set_wait(&env.state.pool, second, Some(1000), &[first], 1).await.unwrap();
    let now = later();
    assert_eq!(tick(&env.state, now).await.unwrap(), 0, "the date passed but the item is open");
    iq::close(&env.state.pool, first, "ok", false, By::Agent, now).await.unwrap();
    assert_eq!(tick(&env.state, now).await.unwrap(), 1);
}

#[tokio::test]
async fn three_wakes_a_day_and_a_new_wait_does_not_reset_the_count() {
    let env = common::env().await;
    let mut jobs = Vec::new();
    for name in ["alpha", "beta", "gamma", "delta"] {
        jobs.push(due_todo(&env, name).await);
    }
    let now = later();
    assert_eq!(tick(&env.state, now).await.unwrap(), 3);
    assert_eq!(woken(&env, jobs[3].2).await, None, "the fourth topic waits");
    set_wait(&env.state.pool, jobs[0].2, Some(2000), &[], now).await.unwrap();
    assert_eq!(woken(&env, jobs[0].2).await, None, "a changed wait can wake again");
    for job in &jobs {
        env.idle(job.0).await;
    }
    assert_eq!(tick(&env.state, now + DAY - MIN).await.unwrap(), 0);
    assert_eq!(tick(&env.state, now + DAY).await.unwrap(), 2);
    assert_eq!(reminders(&env, jobs[3].0).await.len(), 1);
}

#[tokio::test]
async fn the_due_to_dos_of_one_topic_go_in_one_message() {
    let env = common::env().await;
    let (thread, topic, first) = due_todo(&env, "alpha").await;
    let second = agent_todo(&env, topic, None, "another").await;
    set_wait(&env.state.pool, second, Some(1000), &[], 1).await.unwrap();
    assert_eq!(tick(&env.state, later()).await.unwrap(), 1);
    let got = reminders(&env, thread).await;
    assert_eq!(got.len(), 1);
    assert!(got[0].contains("2 of your own to-dos are due") && got[0].contains(&format!("#{first} ")) && got[0].contains(&format!("#{second} ")), "{}", got[0]);
}

#[tokio::test]
async fn a_held_back_reminder_stays_due_and_goes_at_a_later_tick() {
    let env = common::env().await;
    let (thread, topic, id) = due_todo(&env, "alpha").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.idle(thread).await;
    let now = later();
    let held = async |why: &str| {
        assert_eq!(tick(&env.state, now).await.unwrap(), 0, "{why}");
        assert_eq!(woken(&env, id).await, None, "{why}");
    };
    let limits = |refuse: Option<&str>, exhausted: bool| *env.state.accounts.limits.lock().unwrap() = Some((now, Limits { refuse: refuse.map(str::to_string), exhausted }));

    limits(None, true);
    held("every account is full").await;
    limits(Some("over the guard"), false);
    held("the limits refuse").await;
    *env.state.accounts.limits.lock().unwrap() = None;
    let file = &env.state.config.rate_limits_path;
    std::fs::write(file, format!(r#"{{"five_hour":{{"used_percentage":95}},"updated_at":{}}}"#, now / 1000)).unwrap();
    held("the limits file says 95 percent").await;
    std::fs::remove_file(file).unwrap();

    let link = env.state.config.net_dir.join("wlo1");
    std::fs::create_dir_all(link.join("device")).unwrap();
    std::fs::write(link.join("operstate"), "down\n").unwrap();
    held("offline").await;
    std::fs::remove_dir_all(link).unwrap();

    let running = env.state.workers.get(thread).unwrap();
    running.status_for_tests().turn_open = true;
    held("a turn is running").await;
    running.status_for_tests().turn_open = false;

    sql(&env, format!("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES ({thread}, 'question', '{{}}', 1)")).await;
    held("a question is open").await;
    sql(&env, "DELETE FROM pending".into()).await;

    nier::services::held::hold(&env.state, thread, "queued", None).await.unwrap();
    held("a held message waits").await;
    sql(&env, "DELETE FROM held_messages".into()).await;

    sql(&env, format!("UPDATE events SET ts = {} WHERE thread_id = {thread}", now - 5 * MIN)).await;
    held("the thread spoke 5 minutes ago").await;
    sql(&env, "UPDATE events SET ts = 1".into()).await;

    sql(&env, format!("UPDATE threads SET state = 'paused' WHERE id = {thread}")).await;
    held("the thread is paused").await;
    sql(&env, format!("UPDATE threads SET state = 'active' WHERE id = {thread}")).await;
    for state in ["paused", "archived"] {
        sql(&env, format!("UPDATE topics SET state = '{state}' WHERE id = {topic}")).await;
        held(state).await;
    }
    sql(&env, format!("UPDATE topics SET state = 'active' WHERE id = {topic}")).await;

    assert_eq!(tick(&env.state, now).await.unwrap(), 1);
    assert_eq!(reminders(&env, thread).await.len(), 1);
}

#[tokio::test]
async fn a_reminder_that_cannot_be_sent_is_released_and_retried_an_hour_later() {
    let env = common::env().await;
    let (thread, _, id) = due_todo(&env, "alpha").await;
    let now = later();
    env.disk.set_free(0);
    nier::services::disk::check_once(&env.state).await;
    assert_eq!(tick(&env.state, now).await.unwrap(), 0);
    assert_eq!(woken(&env, id).await, None);
    assert_eq!(nier::db::item_wake::wakes_since(&env.state.pool, 0).await.unwrap(), 0);
    env.disk.set_free(10 << 30);
    for _ in 0..5 {
        nier::services::disk::check_once(&env.state).await;
    }
    assert_eq!(tick(&env.state, now + 59 * MIN).await.unwrap(), 0);
    assert_eq!(tick(&env.state, now + HOUR).await.unwrap(), 1);
    assert_eq!(reminders(&env, thread).await.len(), 1);
}

#[tokio::test]
async fn an_item_that_came_due_is_published_once_even_while_held_back() {
    let env = common::env().await;
    let (thread, _, id) = due_todo(&env, "alpha").await;
    sql(&env, format!("UPDATE threads SET state = 'paused' WHERE id = {thread}")).await;
    let mut rx = env.state.bus.subscribe();
    let now = later();
    for _ in 0..2 {
        assert_eq!(tick(&env.state, now).await.unwrap(), 0);
    }
    let mut shown = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if let nier::services::stream::StreamMsg::Item(v) = m {
            shown.push((v.id, v.wait.map(|w| w.text)));
        }
    }
    assert_eq!(shown, vec![(id, Some("due".to_string()))]);
}
