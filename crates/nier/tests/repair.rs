mod common;
use nier::engine::{EngineEventKind, InputBox, Key};
use nier::services::bugs::BugKind;
use nier::services::workers;
use serde_json::{Value, json};

struct Rig {
    env: common::Env,
    thread: i64,
    name: String,
}

async fn rig() -> Rig {
    let env = common::env_with(|c| {
        c.undelivered_secs = 0;
        c.stuck_secs = 3600;
    })
    .await;
    let thread = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "boot"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let name = env.engine.names()[0].clone();
    env.engine.set_no_echo(true);
    Rig { env, thread, name }
}

async fn type_without_echo(r: &Rig, text: &str) -> i64 {
    let (s, v) = r.env.call("POST", &format!("/api/threads/{}/messages", r.thread), Some(json!({"text": text}))).await;
    assert_eq!(s, 200, "{v}");
    let id = v["event_id"].as_i64().unwrap();
    r.env.wait_delivery(r.thread, id, "delivered").await;
    id
}

async fn body(r: &Rig, id: i64) -> Value {
    r.env.events(r.thread).await.into_iter().find(|e| e["id"] == id).unwrap()["body"].clone()
}

async fn sweep(r: &Rig, at: i64) -> workers::SweepReport {
    workers::sweep_once(&r.env.state, nier::db::now_ms() + at).await
}

#[tokio::test]
async fn text_typed_without_its_enter_gets_one_enter_and_is_then_read() {
    let r = rig().await;
    let id = type_without_echo(&r, "typed but not sent").await;
    r.env.engine.set_input_box(&r.name, InputBox::Text("typed but not sent".into()));
    let report = sweep(&r, 5000).await;
    assert_eq!((report.repaired, report.undelivered), (1, 0));
    assert_eq!(r.env.engine.pressed(&r.name), vec![Key::Enter]);
    assert_eq!(body(&r, id).await["repair"], "enter");
    r.env.engine.push(&r.name, EngineEventKind::UserText { text: "typed but not sent".into() });
    common::wait_for("read after the enter", async || body(&r, id).await["read_by"] == "echo").await;
    let report = sweep(&r, 9000).await;
    assert_eq!((report.repaired, report.undelivered), (0, 0));
    assert_eq!(r.env.sink.count_of(BugKind::MessageNotDelivered), 0);
}

#[tokio::test]
async fn an_empty_box_gets_one_resend_through_the_lane_and_never_a_second_repair() {
    let r = rig().await;
    let id = type_without_echo(&r, "swallowed whole").await;
    let before = r.env.engine.sent(&r.name).len();
    r.env.engine.set_input_box(&r.name, InputBox::Text(String::new()));
    assert_eq!(sweep(&r, 5000).await.repaired, 1);
    let sent = r.env.wait_sent(&r.name, before + 1).await;
    assert_eq!(sent.iter().filter(|t| t.as_str() == "swallowed whole").count(), 2);
    assert_eq!(body(&r, id).await["repair"], "resend");
    assert!(r.env.engine.pressed(&r.name).is_empty());
    assert_eq!(sweep(&r, 5500).await.repaired, 0);
    assert_eq!(r.env.engine.sent(&r.name).len(), before + 1);
}

#[tokio::test]
async fn an_engine_that_cannot_read_its_box_is_treated_as_empty() {
    let r = rig().await;
    type_without_echo(&r, "pi style").await;
    let before = r.env.engine.sent(&r.name).len();
    assert_eq!(sweep(&r, 5000).await.repaired, 1);
    r.env.wait_sent(&r.name, before + 1).await;
}

#[tokio::test]
async fn other_text_in_the_box_turns_the_message_red_at_once_and_nothing_is_sent() {
    let r = rig().await;
    let id = type_without_echo(&r, "my message").await;
    let before = r.env.engine.sent(&r.name).len();
    r.env.engine.set_input_box(&r.name, InputBox::Text("something the person typed in the terminal".into()));
    let report = sweep(&r, 5000).await;
    assert_eq!((report.repaired, report.undelivered), (0, 1));
    let b = body(&r, id).await;
    assert_eq!((b["delivery"].as_str(), b["error"].as_str()), (Some("failed"), Some("not delivered: the agent never read it")));
    assert!(r.env.engine.pressed(&r.name).is_empty());
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(r.env.engine.sent(&r.name).len(), before);
    assert_eq!(r.env.sink.count_of(BugKind::MessageNotDelivered), 1);
    let (s, _) = r.env.call("POST", &format!("/api/threads/{}/messages/{id}/retry", r.thread), None).await;
    assert_eq!(s, 200);
    assert!(body(&r, id).await.get("repair").is_none());
}

#[tokio::test]
async fn a_hidden_box_keeps_the_candidate_for_the_next_sweep() {
    let r = rig().await;
    let id = type_without_echo(&r, "behind a dialog").await;
    r.env.engine.set_input_box(&r.name, InputBox::Hidden);
    let report = sweep(&r, 5000).await;
    assert_eq!((report.repaired, report.undelivered), (0, 0));
    assert!(body(&r, id).await.get("repair").is_none());
    r.env.engine.set_input_box(&r.name, InputBox::Text("behind a dialog".into()));
    assert_eq!(sweep(&r, 6000).await.repaired, 1);
}

#[tokio::test]
async fn no_echo_after_the_repair_turns_each_message_red_with_exactly_one_bug_event_each() {
    let r = rig().await;
    let a = type_without_echo(&r, "first lost").await;
    let b = type_without_echo(&r, "second lost").await;
    assert_eq!(sweep(&r, 5000).await.repaired, 1);
    let report = sweep(&r, 6000).await;
    assert_eq!((report.undelivered, report.repaired), (1, 1));
    let report = sweep(&r, 7000).await;
    assert_eq!(report.undelivered, 1);
    assert_eq!(sweep(&r, 8000).await.undelivered, 0);
    for id in [a, b] {
        assert_eq!(body(&r, id).await["delivery"], "failed");
    }
    let reports = r.env.sink.reports.lock().unwrap().clone();
    let reds: Vec<_> = reports.iter().filter(|x| x.kind == BugKind::MessageNotDelivered).collect();
    assert_eq!(reds.len(), 2);
    assert_eq!(reds[0].fingerprint, reds[1].fingerprint);
    let ids: Vec<String> = reds.iter().map(|x| x.context.fields.iter().find(|(k, _)| k == "event_id").unwrap().1.clone()).collect();
    assert_eq!(ids, vec![a.to_string(), b.to_string()]);
    for red in reds {
        let keys: Vec<&str> = red.context.fields.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["thread_id", "topic_id", "event_id", "repair"]);
    }
}

#[tokio::test]
async fn a_message_sent_less_than_the_wait_ago_is_not_touched() {
    let env = common::env_with(|c| c.undelivered_secs = 30).await;
    let thread = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "boot"}))).await;
    env.wait_events(thread, 2).await;
    env.engine.set_no_echo(true);
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "fresh"}))).await;
    env.settle(thread).await;
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 5000).await;
    assert_eq!((report.repaired, report.undelivered), (0, 0));
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 31_000).await;
    assert_eq!(report.repaired, 1);
}

async fn catching_up(r: &Rig) {
    let running = r.env.state.workers.get(r.thread).unwrap();
    common::wait_for("the pump starting the catch-up", async || running.read(|s| s.catching_up())).await;
}

#[tokio::test]
async fn nothing_is_resent_or_marked_red_while_catching_up_and_a_late_echo_is_claimed_once() {
    let r = rig().await;
    let text = "typed before the restart";
    let id = type_without_echo(&r, text).await;
    r.env.engine.set_input_box(&r.name, InputBox::Text(String::new()));
    let sent = r.env.engine.sent(&r.name);
    r.env.engine.push(&r.name, EngineEventKind::CatchUp { restore_until: 0, until: 100 });
    catching_up(&r).await;

    for at in [5000, 20_000, 60_000] {
        let report = sweep(&r, at).await;
        assert_eq!((report.repaired, report.undelivered), (0, 0), "at +{at}");
    }
    assert_eq!(r.env.engine.sent(&r.name), sent, "nothing is typed again");
    assert!(body(&r, id).await.get("repair").is_none());
    assert_eq!(r.env.sink.count_of(BugKind::MessageNotDelivered), 0);

    r.env.engine.push(&r.name, EngineEventKind::UserText { text: text.into() });
    r.env.engine.push(&r.name, EngineEventKind::Followed { offset: 100 });
    r.env.engine.push(&r.name, EngineEventKind::CaughtUp);
    common::wait_for("the echo claimed", async || body(&r, id).await["read_by"] == "echo").await;
    assert_eq!(body(&r, id).await["delivery"], "delivered");
    assert_eq!(sweep(&r, 90_000).await.repaired, 0);
    let rows = r.env.events(r.thread).await.into_iter().filter(|e| e["kind"] == "user_text" && e["body"]["text"] == text).count();
    assert_eq!(rows, 1);
    assert_eq!(r.env.sink.count_of(BugKind::MessageNotDelivered), 0);
}

#[tokio::test]
async fn a_replayed_turn_end_flushes_nothing_and_one_flush_follows_the_catch_up_when_idle() {
    let r = rig().await;
    r.env.idle(r.thread).await;
    nier::services::held::hold(&r.env.state, r.thread, "held text", None).await.unwrap();
    let flushed = || r.env.engine.sent(&r.name).iter().filter(|t| t.contains("held text")).count();
    r.env.engine.push(&r.name, EngineEventKind::CatchUp { restore_until: 0, until: 100 });
    catching_up(&r).await;
    r.env.engine.push(&r.name, EngineEventKind::UserText { text: "an old question".into() });
    r.env.engine.push(&r.name, EngineEventKind::AssistantText { text: "an old answer".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    r.env.engine.push(&r.name, EngineEventKind::TurnEnd);
    r.env.engine.push(&r.name, EngineEventKind::Followed { offset: 100 });
    common::wait_for("the replayed turn handled", async || r.env.state.workers.get(r.thread).unwrap().read(|s| s.catch_up.as_ref().is_some_and(|c| c.offset == 100))).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(flushed(), 0);
    assert_eq!(sweep(&r, 600_000).await.repaired, 0);
    assert_eq!(flushed(), 0, "the sweeper does not flush the held text either");

    r.env.engine.push(&r.name, EngineEventKind::CaughtUp);
    common::wait_for("the held text sent", async || flushed() == 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(flushed(), 1);
}
