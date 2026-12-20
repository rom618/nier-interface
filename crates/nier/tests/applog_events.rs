mod common;
use nier::services::applog::{self, Line};
use nier::services::bugs::{self, BugContext, BugKind};
use nier::services::workers;
use serde_json::json;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;

fn capture() -> (tracing::subscriber::DefaultGuard, applog::Feed) {
    let (layer, feed) = applog::channel();
    let sub = tracing_subscriber::registry().with(layer.with_filter(applog::filter()));
    (tracing::subscriber::set_default(sub), feed)
}

fn find<'a>(lines: &'a [Line], msg: &str) -> &'a Line {
    lines.iter().find(|l| l.msg == msg).unwrap_or_else(|| panic!("no line {msg:?} in {:?}", lines.iter().map(|l| l.msg.as_str()).collect::<Vec<_>>()))
}

#[tokio::test]
async fn uc_applog_1_worker_events_carry_ids_and_nothing_private() {
    let env = common::env().await;
    let (_guard, mut feed) = capture();
    let secret_topic = "Secret Topic Name";
    let secret_text = "my private sentence about /home/someone/secret.txt";
    let t = env.new_thread(secret_topic).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": secret_text}))).await;
    assert_eq!(s, 200);
    env.settle(t).await;
    env.wait_events(t, 2).await;
    let lines = feed.drain();
    let start = find(&lines, "worker start");
    assert_eq!(start.component, "workers");
    assert_eq!(start.ids["thread"], t.to_string());
    assert!(start.ids.contains_key("worker") && start.ids.contains_key("topic"));
    assert_eq!(start.fields["reason"], "cold");
    let sent = find(&lines, "message sent");
    assert_eq!(sent.ids["thread"], t.to_string());
    assert_eq!(sent.fields["chars"], secret_text.chars().count());
    let dump = serde_json::to_string(&lines.iter().map(|l| (&l.component, &l.ids, &l.msg, &l.fields)).collect::<Vec<_>>()).unwrap();
    for private in [secret_text, secret_topic, "someone", "secret.txt", "/home"] {
        assert!(!dump.contains(private), "a log line carries {private:?}: {dump}");
    }
}

#[tokio::test]
async fn uc_applog_5_a_died_worker_logs_the_death_and_a_bug_line_with_the_ids() {
    let env = common::env().await;
    let (_guard, mut feed) = capture();
    let t = env.new_thread("job").await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    assert_eq!(s, 200);
    env.settle(t).await;
    env.wait_events(t, 2).await;
    feed.drain();
    env.engine.die("nier-1");
    workers::sweep_once(&env.state, nier::db::now_ms()).await;
    let lines = feed.drain();
    let died = find(&lines, "worker died");
    assert_eq!(died.level, "error");
    assert_eq!(died.ids["thread"], t.to_string());
    assert_eq!(died.fields["cause"], "gone_at_check");
    let bug = find(&lines, "bug");
    assert_eq!(bug.level, "error");
    assert_eq!(bug.component, "bugs");
    assert_eq!(bug.ids["bug"], "nier:WorkerDied");
    assert_eq!(bug.ids["thread"], t.to_string());
    assert!(bug.ids.contains_key("worker") && bug.ids.contains_key("topic"));
    assert_eq!(bug.fields["count"], 1);
}

#[tokio::test]
async fn uc_applog_5_every_occurrence_is_logged_even_when_the_event_is_held_back() {
    let env = common::env().await;
    let (_guard, mut feed) = capture();
    for _ in 0..3 {
        bugs::report_with(&env.state, BugKind::HandoffStale, None, "handoff /home/x/y is stale", BugContext::default().with("thread_id", 5)).await;
    }
    assert_eq!(env.sink.count_of(BugKind::HandoffStale), 1);
    let lines = feed.drain();
    let bugs_lines: Vec<&Line> = lines.iter().filter(|l| l.msg == "bug").collect();
    assert_eq!(bugs_lines.len(), 3);
    assert_eq!(bugs_lines[2].fields["count"], 3);
    assert_eq!(bugs_lines[0].ids["thread"], "5");
    assert!(!serde_json::to_string(&lines.iter().map(|l| &l.fields).collect::<Vec<_>>()).unwrap().contains("/home"));
}

#[tokio::test]
async fn uc_applog_1_permissions_and_agent_writes_are_logged_by_id() {
    let env = common::env().await;
    let (_guard, mut feed) = capture();
    let t = env.new_thread("job").await;
    let id = nier::services::pending::open(&env.state, t, None, "question", &json!({"text": "private question text"})).await.unwrap();
    nier::services::agent_log::record(&env.state, "ciel-key", "POST /api/agent/items/{id}/close", 200, "closed item 3", None).await;
    nier::services::agent_log::record(&env.state, "ciel-key", "POST /api/agent/items", 500, "failed", None).await;
    let lines = feed.drain();
    let asked = find(&lines, "pending asked");
    assert_eq!(asked.ids["pending"], id.to_string());
    assert_eq!(asked.ids["thread"], t.to_string());
    let write = find(&lines, "agent write applied");
    assert_eq!(write.ids["key"], "ciel-key");
    assert_eq!(write.fields["route"], "POST /api/agent/items/{id}/close");
    assert_eq!(find(&lines, "agent route failed").level, "error");
    assert!(!serde_json::to_string(&lines.iter().map(|l| &l.fields).collect::<Vec<_>>()).unwrap().contains("private question"));
}
