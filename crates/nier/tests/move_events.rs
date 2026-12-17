mod common;
use serde_json::{Value, json};

async fn topic(env: &common::Env, name: &str, kind: &str) -> (i64, i64) {
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": kind}))).await;
    assert_eq!(s, 200, "{t}");
    (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

async fn say(env: &common::Env, thread: i64, text: &str) {
    let n = env.events(thread).await.len();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": text}))).await;
    env.wait_events(thread, n + 2).await;
    env.settle(thread).await;
    for _ in 0..400 {
        if env.state.workers.get(thread).is_none_or(|w| !w.status_for_tests().working) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the turn of thread {thread} did not end");
}

async fn talk(env: &common::Env, thread: i64) -> Vec<(i64, i64)> {
    env.events(thread).await.iter().filter(|e| e["kind"] == "user_text" || e["kind"] == "assistant_text").map(|e| (e["id"].as_i64().unwrap(), e["seq"].as_i64().unwrap())).collect()
}

async fn area_with_two_threads(env: &common::Env) -> (i64, i64, i64) {
    let (area, first) = topic(env, "area", "area").await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "second", "kind": "area", "parent_topic": area}))).await;
    assert_eq!(s, 200, "{t}");
    (area, first, t["threads"][1]["id"].as_i64().unwrap())
}

async fn mv(env: &common::Env, thread: i64, from: i64, to: Option<i64>, to_thread: i64, dry_run: bool) -> Result<Value, nier::error::ServiceError> {
    nier::services::move_events::apply(&env.state, thread, from, to, to_thread, "test", dry_run).await.map(|o| serde_json::to_value(o).unwrap())
}

async fn undo(env: &common::Env, id: i64, dry_run: bool) -> (u16, Value) {
    let (s, v) = env.call("POST", &format!("/api/sort/applied/{id}/undo"), Some(json!({"dry_run": dry_run}))).await;
    (s.as_u16(), v)
}

async fn span(env: &common::Env, thread: i64, from: i64, to: Option<i64>) -> usize {
    nier::db::sort::range_events(&env.state.pool, thread, from, to).await.unwrap().len()
}

fn by_text(events: &[Value], text: &str) -> Value {
    events.iter().find(|e| e["kind"] == "user_text" && e["body"]["text"] == text).unwrap().clone()
}

fn code(r: Result<Value, nier::error::ServiceError>) -> u16 {
    r.unwrap_err().status().as_u16()
}

async fn applied_count(env: &common::Env) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM sort_applied").fetch_one(&env.state.pool).await.unwrap()
}

#[tokio::test]
async fn uc_move_events_1_a_span_moves_after_the_last_message_of_another_thread_and_undo_puts_it_back() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    for t in ["one", "two", "three"] {
        say(&env, first, t).await;
    }
    say(&env, second, "before").await;
    let bf = talk(&env, first).await;
    let bs = talk(&env, second).await;
    let events = env.events(first).await;
    let two = by_text(&events, "two");
    let three = by_text(&events, "three");
    let from = two["id"].as_i64().unwrap();
    let to: i64 = sqlx::query_scalar("SELECT id FROM events WHERE thread_id = ? AND seq < ? ORDER BY seq DESC LIMIT 1").bind(first).bind(three["seq"].as_i64().unwrap()).fetch_one(&env.state.pool).await.unwrap();
    let n = span(&env, first, from, Some(to)).await;

    let v = mv(&env, first, from, Some(to), second, true).await.unwrap();
    assert_eq!(v["summary"], format!("moves {n} events from area to second"));
    assert!(v["id"].is_null());
    assert_eq!(v["plan"][0], format!("move {n} events of area (area) after the last message of second (area)"));
    assert_eq!(talk(&env, first).await, bf);

    let v = mv(&env, first, from, Some(to), second, false).await.unwrap();
    let id = v["id"].as_i64().unwrap();
    let on_second = talk(&env, second).await;
    assert_eq!(on_second[..bs.len()], bs[..]);
    let last_old = bs.last().unwrap().1;
    let added = &on_second[bs.len()..];
    assert!(!added.is_empty() && added.iter().all(|(_, s)| *s > last_old));
    let added_ids: Vec<i64> = added.iter().map(|(i, _)| *i).collect();
    let expected: Vec<i64> = bf.iter().filter(|(i, _)| added_ids.contains(i)).map(|(i, _)| *i).collect();
    assert_eq!(added_ids, expected);
    assert!(added_ids.contains(&from));
    let left: Vec<(i64, i64)> = bf.iter().filter(|(i, _)| !added_ids.contains(i)).copied().collect();
    assert_eq!(talk(&env, first).await, left);

    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    assert_eq!(list[0]["action"], "move_events");

    let (s, u) = undo(&env, id, true).await;
    assert_eq!(s, 200, "{u}");
    assert_eq!(u["changes"][0], format!("put {n} events back in area"));
    let (s, u) = undo(&env, id, false).await;
    assert_eq!(s, 200, "{u}");
    assert_eq!(talk(&env, first).await, bf);
    assert_eq!(talk(&env, second).await, bs);
    assert_eq!(undo(&env, id, false).await.0, 409);
}

#[tokio::test]
async fn uc_move_events_2_into_an_archived_thread_of_another_topic_with_its_items() {
    let env = common::env().await;
    let pool = &env.state.pool;
    let (src, st) = topic(&env, "src", "task").await;
    let (dst, dt) = topic(&env, "dst", "task").await;
    say(&env, st, "one").await;
    say(&env, st, "two").await;
    say(&env, dt, "old").await;
    nier::db::topics::set_thread_archived(pool, dt, true).await.unwrap();
    let events = env.events(st).await;
    let two = by_text(&events, "two");
    let from = two["id"].as_i64().unwrap();
    let ev = events.iter().find(|e| e["kind"] == "assistant_text" && e["seq"].as_i64() > two["seq"].as_i64()).unwrap()["id"].as_i64().unwrap();
    let item = nier::db::items::insert(pool, &nier::db::items::NewItem { kind: "later".into(), short: "x".into(), text: "x".into(), topic_id: Some(src), thread_id: Some(st), event_id: Some(ev), allow_other: true, ..Default::default() }, 1).await.unwrap().id;
    let (bst, bdt) = (talk(&env, st).await, talk(&env, dt).await);

    let v = mv(&env, st, from, None, dt, true).await.unwrap();
    let plan: Vec<&str> = v["plan"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert!(plan.contains(&"unarchive the thread dst of dst"), "{plan:?}");
    assert!(plan.contains(&"move 1 item made from those messages to dst"), "{plan:?}");

    let v = mv(&env, st, from, None, dt, false).await.unwrap();
    let id = v["id"].as_i64().unwrap();
    assert!(!nier::db::topics::get_thread(pool, dt).await.unwrap().unwrap().archived);
    let at: (Option<i64>, Option<i64>) = sqlx::query_as("SELECT thread_id, topic_id FROM items WHERE id = ?").bind(item).fetch_one(pool).await.unwrap();
    assert_eq!(at, (Some(dt), Some(dst)));
    let fts: Option<i64> = sqlx::query_scalar("SELECT topic_id FROM events_fts WHERE rowid = ?").bind(ev).fetch_optional(pool).await.unwrap();
    match fts {
        Some(t) => assert_eq!(t, dst),
        None => assert_eq!(sqlx::query_scalar::<_, i64>("SELECT thread_id FROM events WHERE id = ?").bind(ev).fetch_one(pool).await.unwrap(), dt),
    }
    assert_eq!(talk(&env, st).await.len(), 2, "only the first exchange stays");
    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    assert!(list[0]["summary"].as_str().unwrap().ends_with("from src to dst"), "{list}");

    let (s, u) = undo(&env, id, false).await;
    assert_eq!(s, 200, "{u}");
    assert!(u["changes"].as_array().unwrap().iter().any(|c| c == "archive the thread dst again"), "{u}");
    assert!(nier::db::topics::get_thread(pool, dt).await.unwrap().unwrap().archived);
    let at: (Option<i64>, Option<i64>) = sqlx::query_as("SELECT thread_id, topic_id FROM items WHERE id = ?").bind(item).fetch_one(pool).await.unwrap();
    assert_eq!(at, (Some(st), Some(src)));
    assert_eq!(talk(&env, st).await, bst);
    assert_eq!(talk(&env, dt).await, bdt);
}

#[tokio::test]
async fn uc_move_events_3_bad_moves_are_refused_and_change_nothing() {
    let env = common::env().await;
    let pool = &env.state.pool;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    let (other, ot) = topic(&env, "other", "task").await;
    let before = talk(&env, first).await;
    let events = env.events(first).await;
    let one = by_text(&events, "one")["id"].as_i64().unwrap();
    let two = by_text(&events, "two")["id"].as_i64().unwrap();

    assert_eq!(code(mv(&env, first, two, None, first, true).await), 400);
    assert_eq!(code(mv(&env, first, 999999, None, second, true).await), 400);
    assert_eq!(code(mv(&env, first, two, Some(one), second, true).await), 400);
    assert_eq!(code(mv(&env, 9999, two, None, second, true).await), 404);
    assert_eq!(code(mv(&env, first, two, None, 9999, true).await), 404);

    sqlx::query("UPDATE topics SET state='archived' WHERE id = ?").bind(other).execute(pool).await.unwrap();
    assert_eq!(code(mv(&env, first, two, None, ot, true).await), 409);
    sqlx::query("UPDATE topics SET state='active' WHERE id = ?").bind(other).execute(pool).await.unwrap();
    sqlx::query("UPDATE threads SET state='done' WHERE id = ?").bind(ot).execute(pool).await.unwrap();
    assert_eq!(code(mv(&env, first, two, None, ot, true).await), 409);
    sqlx::query("UPDATE threads SET state='active' WHERE id = ?").bind(ot).execute(pool).await.unwrap();

    for t in [second, first] {
        sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 1)").bind(t).execute(pool).await.unwrap();
        assert_eq!(code(mv(&env, first, two, None, second, true).await), 409);
        sqlx::query("DELETE FROM pending WHERE thread_id = ?").bind(t).execute(pool).await.unwrap();
    }

    assert_eq!(talk(&env, first).await, before);
    assert_eq!(applied_count(&env).await, 0);
}

#[tokio::test]
async fn uc_move_events_4_undo_is_refused_once_either_side_has_new_messages() {
    let env = common::env().await;
    let pool = &env.state.pool;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    let id = mv(&env, first, two, None, second, false).await.unwrap()["id"].as_i64().unwrap();
    say(&env, second, "more").await;
    assert_eq!(undo(&env, id, false).await.0, 409);

    let (_area, a, b) = {
        let (t, a) = topic(&env, "area2", "area").await;
        let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": "second2", "kind": "area", "parent_topic": t}))).await;
        assert_eq!(s, 200, "{v}");
        (t, a, v["threads"][1]["id"].as_i64().unwrap())
    };
    for t in ["one", "two", "three", "four"] {
        say(&env, a, t).await;
    }
    let events = env.events(a).await;
    let from = by_text(&events, "two");
    let three = by_text(&events, "three");
    let to: i64 = sqlx::query_scalar("SELECT id FROM events WHERE thread_id = ? AND seq > ? AND seq < ? ORDER BY seq DESC LIMIT 1").bind(a).bind(three["seq"].as_i64().unwrap()).bind(by_text(&events, "four")["seq"].as_i64().unwrap()).fetch_one(pool).await.unwrap();
    let id = mv(&env, a, from["id"].as_i64().unwrap(), Some(to), b, false).await.unwrap()["id"].as_i64().unwrap();
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json) VALUES (?, ?, 1, 'notice', 'system', '{}')").bind(a).bind(from["seq"].as_i64().unwrap()).execute(pool).await.unwrap();
    assert_eq!(undo(&env, id, false).await.0, 409);
}

#[tokio::test]
async fn uc_move_events_5_the_agent_route_defaults_to_a_dry_run_and_is_undone_by_the_agent() {
    let env = common::env().await;
    let pool = &env.state.pool;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    let before = talk(&env, first).await;
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    let write = nier::services::agent_keys::create(pool, "agent", "write").await.unwrap();
    let read = nier::services::agent_keys::create(pool, "ro", "read").await.unwrap();
    let call = async |key: &str, path: &str, body: Value| {
        let auth = format!("Bearer {key}");
        let (s, v) = env.call_with("POST", path, Some(body), &[("authorization", auth.as_str())]).await;
        (s.as_u16(), v)
    };
    let route = format!("/api/agent/threads/{first}/events/move");

    let (s, v) = call(&write, &route, json!({"from_event": two, "to_thread": second})).await;
    assert_eq!((s, v["dry_run"].as_bool()), (200, Some(true)), "{v}");
    assert_eq!(talk(&env, first).await, before);

    let (s, v) = call(&write, &route, json!({"from_event": two, "to_thread": second, "dry_run": false})).await;
    assert_eq!(s, 200, "{v}");
    let id = v["id"].as_i64().unwrap();
    assert_ne!(talk(&env, first).await, before);
    let log = env.call("GET", "/api/agent-writes", None).await.1;
    assert!(log.as_array().unwrap().iter().any(|r| r["route"] == "POST /api/agent/threads/{id}/events/move"), "{log}");

    assert_eq!(call(&read, &route, json!({"from_event": two, "to_thread": second})).await.0, 403);
    assert_eq!(call(&write, "/api/agent/threads/9999/events/move", json!({"from_event": two, "to_thread": second})).await.0, 404);
    assert_eq!(call(&write, &route, json!({"from_event": two, "to_thread": second, "bogus": 1})).await.0, 400);

    let (s, v) = call(&write, &format!("/api/agent/undo/{id}"), json!({"dry_run": false})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(talk(&env, first).await, before);
}

#[tokio::test]
async fn uc_move_events_6_a_thread_that_is_receiving_a_message_is_refused() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    nier::services::workers::stop_thread(&env.state, first).await.unwrap();
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    let before = talk(&env, second).await;
    env.engine.set_hold_start(true);
    let (s, v) = env.call("POST", &format!("/api/threads/{first}/messages"), Some(json!({"text": "three"}))).await;
    assert_eq!(s, 200, "{v}");
    for _ in 0..200 {
        if env.state.lanes.busy(first) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(env.state.lanes.busy(first));
    let err = mv(&env, first, two, None, second, false).await.unwrap_err();
    assert_eq!(err.status().as_u16(), 409);
    assert!(err.to_string().contains("receiving a message"), "{err}");
    assert_eq!(talk(&env, second).await, before);
    env.engine.set_hold_start(false);
    env.settle(first).await;
}

#[tokio::test]
async fn uc_move_events_7_undo_waits_for_both_workers_to_stop() {
    let env = common::env().await;
    let pool = &env.state.pool;
    let (_area, first, second) = area_with_two_threads(&env).await;
    for t in ["one", "two", "three", "four"] {
        say(&env, first, t).await;
    }
    let events = env.events(first).await;
    let from = by_text(&events, "two");
    let three = by_text(&events, "three");
    let to: i64 = sqlx::query_scalar("SELECT id FROM events WHERE thread_id = ? AND seq > ? AND seq < ? ORDER BY seq DESC LIMIT 1").bind(first).bind(three["seq"].as_i64().unwrap()).bind(by_text(&events, "four")["seq"].as_i64().unwrap()).fetch_one(pool).await.unwrap();
    let moved = span(&env, first, from["id"].as_i64().unwrap(), Some(to)).await;
    let id = mv(&env, first, from["id"].as_i64().unwrap(), Some(to), second, false).await.unwrap()["id"].as_i64().unwrap();
    let on_second = talk(&env, second).await;
    assert!(!on_second.is_empty() && moved > 0);
    say(&env, first, "five").await;
    env.state.workers.get(first).unwrap().status_for_tests().bg_shells.push(nier::services::workers::BgShell { id: "b1".into(), command: "sleep 9".into(), started: 1, ended: None });
    let (s, v) = undo(&env, id, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("could not be stopped"), "{v}");
    assert_eq!(talk(&env, second).await, on_second);
    env.state.workers.get(first).unwrap().status_for_tests().bg_shells[0].ended = Some(2);
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 1)").bind(second).execute(pool).await.unwrap();
    let (s, v) = undo(&env, id, false).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("waits for an answer"), "{v}");
    sqlx::query("DELETE FROM pending WHERE thread_id = ?").bind(second).execute(pool).await.unwrap();
    let (s, v) = undo(&env, id, false).await;
    assert_eq!(s, 200, "{v}");
    assert!(talk(&env, second).await.is_empty());
    let back: Vec<i64> = talk(&env, first).await.iter().map(|(i, _)| *i).collect();
    for (i, _) in &on_second {
        assert!(back.contains(i));
    }
}

async fn set_read(env: &common::Env, thread: i64, seq: i64) {
    sqlx::query("UPDATE threads SET read_seq = ? WHERE id = ?").bind(seq).bind(thread).execute(&env.state.pool).await.unwrap();
}

async fn read_of(env: &common::Env, thread: i64) -> i64 {
    nier::db::sort::read_seq(&env.state.pool, thread).await.unwrap()
}

async fn max_of(env: &common::Env, thread: i64) -> i64 {
    nier::db::sort::max_seq(&env.state.pool, thread).await.unwrap()
}

#[tokio::test]
async fn uc_move_events_8_moved_messages_keep_their_read_state() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    say(&env, second, "before").await;
    let two = by_text(&env.events(first).await, "two");
    set_read(&env, second, max_of(&env, second).await).await;
    set_read(&env, first, two["seq"].as_i64().unwrap() - 1).await;
    let before = max_of(&env, second).await;
    mv(&env, first, two["id"].as_i64().unwrap(), None, second, false).await.unwrap();
    let moved = env.events(second).await.into_iter().find(|e| e["id"] == two["id"]).unwrap()["seq"].as_i64().unwrap();
    let read = read_of(&env, second).await;
    assert!(read >= before, "{read} < {before}");
    assert!(read < moved, "{read} >= {moved}");

    let (_area, first, second) = {
        let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "other", "kind": "area"}))).await;
        assert_eq!(s, 200, "{t}");
        let area = t["id"].as_i64().unwrap();
        let (s, t2) = env.call("POST", "/api/topics", Some(json!({"name": "other2", "kind": "area", "parent_topic": area}))).await;
        assert_eq!(s, 200, "{t2}");
        (area, t["threads"][0]["id"].as_i64().unwrap(), t2["threads"][1]["id"].as_i64().unwrap())
    };
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    say(&env, second, "before").await;
    let two = by_text(&env.events(first).await, "two");
    set_read(&env, second, max_of(&env, second).await).await;
    set_read(&env, first, max_of(&env, first).await).await;
    let before = max_of(&env, second).await;
    mv(&env, first, two["id"].as_i64().unwrap(), None, second, false).await.unwrap();
    let read = read_of(&env, second).await;
    assert!(read >= before, "{read} < {before}");
    let last_message: i64 = sqlx::query_scalar("SELECT MAX(seq) FROM events WHERE thread_id = ? AND internal = 0").bind(second).fetch_one(&env.state.pool).await.unwrap();
    assert!(read >= last_message, "{read} < {last_message}");
}

#[tokio::test]
async fn uc_move_events_9_an_item_that_left_the_thread_stays_where_it_is() {
    let env = common::env().await;
    let pool = &env.state.pool;
    let (_src, st) = topic(&env, "src", "task").await;
    let (_dst, dt) = topic(&env, "dst", "task").await;
    let (elsewhere, et) = topic(&env, "elsewhere", "task").await;
    say(&env, st, "one").await;
    say(&env, st, "two").await;
    let events = env.events(st).await;
    let two = by_text(&events, "two");
    let from = two["id"].as_i64().unwrap();
    let ev = events.iter().find(|e| e["kind"] == "assistant_text" && e["seq"].as_i64() > two["seq"].as_i64()).unwrap()["id"].as_i64().unwrap();
    let item = nier::db::items::insert(pool, &nier::db::items::NewItem { kind: "later".into(), short: "x".into(), text: "x".into(), topic_id: Some(elsewhere), thread_id: Some(et), event_id: Some(ev), allow_other: true, ..Default::default() }, 1).await.unwrap().id;

    let v = mv(&env, st, from, None, dt, true).await.unwrap();
    assert!(v["plan"].as_array().unwrap().iter().all(|l| !l.as_str().unwrap().contains("item")), "{v}");
    mv(&env, st, from, None, dt, false).await.unwrap();
    let at: (Option<i64>, Option<i64>) = sqlx::query_as("SELECT thread_id, topic_id FROM items WHERE id = ?").bind(item).fetch_one(pool).await.unwrap();
    assert_eq!(at, (Some(et), Some(elsewhere)));
}

#[tokio::test]
async fn uc_move_events_10_no_move_without_its_undo_record() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    let (before_first, before_second) = (talk(&env, first).await, talk(&env, second).await);
    sqlx::query("CREATE TRIGGER no_applied BEFORE INSERT ON sort_applied BEGIN SELECT RAISE(ABORT, 'refused'); END").execute(&env.state.pool).await.unwrap();
    assert!(mv(&env, first, two, None, second, false).await.is_err());
    assert_eq!(talk(&env, first).await, before_first);
    assert_eq!(talk(&env, second).await, before_second);
    sqlx::query("DROP TRIGGER no_applied").execute(&env.state.pool).await.unwrap();
    let id = mv(&env, first, two, None, second, false).await.unwrap()["id"].as_i64().unwrap();
    assert_eq!(undo(&env, id, false).await.0, 200);
}

#[tokio::test]
async fn uc_move_events_11_a_span_with_a_clear_is_refused() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{first}/command"), Some(json!({"name": "clear"}))).await;
    assert_eq!(s, 200, "{v}");
    say(&env, first, "three").await;
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    let (before_first, before_second) = (talk(&env, first).await, talk(&env, second).await);
    let err = mv(&env, first, two, None, second, false).await.unwrap_err();
    assert_eq!(err.status().as_u16(), 400);
    assert!(err.to_string().contains("clear or a rewind"), "{err}");
    assert_eq!(talk(&env, first).await, before_first);
    assert_eq!(talk(&env, second).await, before_second);
    assert_eq!(applied_count(&env).await, 0);
}

#[tokio::test]
async fn uc_move_events_12_the_chat_is_never_emptied() {
    let env = common::env().await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (s, v) = env.call("GET", "/api/chat", None).await;
    assert_eq!(s, 200, "{v}");
    let chat = v["thread_id"].as_i64().unwrap();
    let (_area, first) = topic(&env, "area", "area").await;
    say(&env, chat, "hi").await;
    let events = env.events(chat).await;
    let hi = by_text(&events, "hi")["id"].as_i64().unwrap();
    let reply = events.iter().find(|e| e["kind"] == "assistant_text").unwrap()["id"].as_i64().unwrap();
    let before = talk(&env, chat).await;
    let err = mv(&env, chat, hi, None, first, false).await.unwrap_err();
    assert_eq!(err.status().as_u16(), 400);
    assert!(err.to_string().contains("Chat keeps its conversation"), "{err}");
    assert_eq!(talk(&env, chat).await, before);
    mv(&env, chat, reply, None, first, false).await.unwrap();
}

async fn bootstrap_of(env: &common::Env, thread: i64) -> String {
    let name: String = sqlx::query_scalar("SELECT tmux_name FROM workers WHERE thread_id = ? ORDER BY id DESC LIMIT 1").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    env.engine.spec(&name).unwrap().bootstrap.unwrap()
}

async fn moved_markers(env: &common::Env) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM events WHERE kind = 'marker' AND internal = 1 AND json_extract(body_json, '$.kind') = 'moved'").fetch_one(&env.state.pool).await.unwrap()
}

#[tokio::test]
async fn uc_move_events_13_both_workers_are_told_what_moved() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    say(&env, second, "before").await;
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    mv(&env, first, two, None, second, false).await.unwrap();
    say(&env, first, "next").await;
    say(&env, second, "next").await;
    let a = bootstrap_of(&env, first).await;
    assert!(a.contains("were moved out of this conversation to the thread second") && a.contains("handoff: fake conversation state"), "{a}");
    let b = bootstrap_of(&env, second).await;
    assert!(b.contains("were moved into this conversation from the thread area"), "{b}");
    assert_eq!(moved_markers(&env).await, 2);
}

#[tokio::test]
async fn uc_move_events_14_after_undo_the_source_is_told_they_came_back() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    say(&env, second, "before").await;
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    let id = mv(&env, first, two, None, second, false).await.unwrap()["id"].as_i64().unwrap();
    let (s, v) = undo(&env, id, false).await;
    assert_eq!(s, 200, "{v}");
    say(&env, first, "next").await;
    let a = bootstrap_of(&env, first).await;
    let out = a.find("were moved out of this conversation").expect("moved out line");
    let back = a.find("came back to their former place").expect("came back line");
    assert!(out < back, "{a}");
    assert_eq!(moved_markers(&env).await, 4);
}

#[tokio::test]
async fn uc_move_events_15_resume_full_is_refused_after_a_move() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    assert!(nier::services::workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped >= 1);
    let events = env.events(first).await;
    let two = by_text(&events, "two")["id"].as_i64().unwrap();
    let reply = events.iter().rev().find(|e| e["kind"] == "assistant_text").unwrap()["id"].as_i64().unwrap();
    mv(&env, first, two, Some(reply), second, false).await.unwrap();
    let (s, v) = env.call("POST", &format!("/api/threads/{first}/resume-full"), None).await;
    assert_eq!(s.as_u16(), 409, "{v}");
    assert!(v.to_string().contains("messages were moved into or out of this conversation after the swap"), "{v}");
}

#[tokio::test]
async fn uc_move_events_16_the_agent_reads_a_thread_in_conversation_order() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "stays").await;
    say(&env, first, "old").await;
    say(&env, second, "new").await;
    let old = by_text(&env.events(first).await, "old")["id"].as_i64().unwrap();
    mv(&env, first, old, None, second, false).await.unwrap();
    let stays = by_text(&env.events(first).await, "stays")["id"].as_i64().unwrap();
    let texts = |rows: &[nier::services::conversation::EventView]| -> Vec<String> { rows.iter().filter(|e| e.kind == "user_text").map(|e| e.body["text"].as_str().unwrap().to_string()).collect() };
    let all = nier::services::agent::thread_events(&env.state, second, None, None).await.unwrap();
    assert_eq!(texts(&all), ["new", "old"]);
    let last_new = all.iter().rev().find(|e| e.seq < all.iter().find(|x| x.kind == "user_text" && x.body["text"] == "old").unwrap().seq).unwrap().id;
    let rest = nier::services::agent::thread_events(&env.state, second, Some(last_new), None).await.unwrap();
    assert_eq!(texts(&rest), ["old"]);
    let err = nier::services::agent::thread_events(&env.state, second, Some(999999), None).await.unwrap_err();
    assert_eq!(err.status().as_u16(), 400);
    let err = nier::services::agent::thread_events(&env.state, second, Some(stays), None).await.unwrap_err();
    assert_eq!(err.status().as_u16(), 400);
}

#[tokio::test]
async fn uc_move_events_17_a_warm_session_does_not_resume_over_a_move() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    say(&env, second, "before").await;
    for thread in [first, second] {
        let session: String = sqlx::query_scalar("SELECT session_id FROM workers WHERE thread_id = ? AND session_id IS NOT NULL ORDER BY id DESC LIMIT 1").bind(thread).fetch_one(&env.state.pool).await.unwrap();
        env.engine.set_session_read(&session, "claude-opus-5-5", 50_000, Some(nier::db::now_ms()));
    }
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    mv(&env, first, two, None, second, false).await.unwrap();
    say(&env, first, "next").await;
    say(&env, second, "next").await;
    for thread in [first, second] {
        let name: String = sqlx::query_scalar("SELECT tmux_name FROM workers WHERE thread_id = ? ORDER BY id DESC LIMIT 1").bind(thread).fetch_one(&env.state.pool).await.unwrap();
        let spec = env.engine.spec(&name).unwrap();
        assert_eq!(spec.resume, None);
        assert!(spec.bootstrap.unwrap().contains("## Messages moved since then"));
    }
}

#[tokio::test]
async fn uc_move_events_18_a_second_identical_move_is_refused_and_the_first_undoes() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    let id = mv(&env, first, two, None, second, false).await.unwrap()["id"].as_i64().unwrap();
    let err = mv(&env, first, two, None, second, false).await.unwrap_err();
    assert!(matches!(err.status().as_u16(), 400 | 409));
    assert_eq!(applied_count(&env).await, 1);
    assert_eq!(undo(&env, id, false).await.0, 200);
    assert_eq!(span(&env, first, two, Some(two)).await, 1);
    assert!(span(&env, second, two, Some(two)).await == 0);
}

#[tokio::test]
async fn uc_move_events_19_snapshots_that_no_longer_match_move_nothing() {
    let env = common::env().await;
    let (area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    let before_first = talk(&env, first).await;
    let before_second = talk(&env, second).await;
    let snaps: Vec<nier::db::sort::EventSnap> = before_first.iter().enumerate().map(|(n, (id, seq))| nier::db::sort::EventSnap { id: *id, thread_id: first, seq: if n == before_first.len() - 1 { seq + 1000 } else { *seq } }).collect();
    let applied_before = applied_count(&env).await;
    let m = nier::db::sort::EventsMove { source_thread: first, target_thread: second, target_topic: area, events: &snaps, items: &[], unarchive: false, read_count: 0, target_was_read: false, source_mark: "{}", target_mark: "{}", now: 1, applied: nier::db::agent::NewApplied { proposal_id: None, action: "move_events", topic_id: Some(area), target: None, before_json: "{}", after_json: "{}", actor: "test", now: 1 } };
    assert_eq!(nier::db::sort::move_events(&env.state.pool, &m).await.unwrap(), None);
    assert_eq!(talk(&env, first).await, before_first);
    assert_eq!(talk(&env, second).await, before_second);
    assert_eq!(applied_count(&env).await, applied_before);
}

#[tokio::test]
async fn uc_move_events_20_the_client_page_shows_a_discreet_marker_and_the_agent_reader_does_not() {
    let env = common::env().await;
    let (_area, first, second) = area_with_two_threads(&env).await;
    say(&env, first, "one").await;
    say(&env, first, "two").await;
    let two = by_text(&env.events(first).await, "two")["id"].as_i64().unwrap();
    mv(&env, first, two, None, second, false).await.unwrap();
    let page = nier::services::conversation::page(&env.state, first, None, None).await.unwrap();
    let marker = page.iter().find(|e| e.kind == "marker" && e.body["kind"] == "moved").unwrap();
    assert!(marker.body["text"].as_str().unwrap().ends_with("moved out"));
    let agent = nier::services::agent::thread_events(&env.state, first, None, None).await.unwrap();
    assert!(agent.iter().all(|e| e.kind != "marker" || e.body["kind"] != "moved"));
}
