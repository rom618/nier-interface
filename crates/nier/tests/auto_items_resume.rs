mod common;
use nier::db::auto_item_checks::{self as checks_q, Check};
use nier::engine::{Engine, EngineEventKind};
use nier::services::auto_items::PREFIX;
use nier::services::auto_items_checks::{cut_off, resume};
use serde_json::{Value, json};
use std::time::Duration;

const REPLY: &str = "C'est corrigé.\n\nTu veux que je déploie en prod maintenant ?";
const NEWER: &str = "Autre chose est prêt.\n\nTu veux que je fusionne maintenant ?";

async fn auto_env() -> common::Env {
    let env = common::env_with(|c| c.auto_items = true).await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    env
}

/// A thread whose worker took one message and has not answered it yet.
async fn busy(env: &common::Env, name: &str) -> (i64, String) {
    env.engine.set_silent(true);
    let t = env.new_thread(name).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "fix the export"}))).await;
    for _ in 0..400 {
        if let Some(r) = env.state.workers.get(t) {
            let worker = r.handle.name.clone();
            if env.engine.sent(&worker).iter().any(|s| s.contains("fix the export")) {
                return (t, worker);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the message never reached a worker");
}

fn say(env: &common::Env, worker: &str, text: &str) {
    env.engine.push(worker, EngineEventKind::AssistantText { text: text.into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.engine.push(worker, EngineEventKind::TurnEnd);
}

fn classifiers(env: &common::Env) -> Vec<String> {
    let mut names: Vec<String> = env.engine.names().into_iter().filter(|n| n.starts_with(PREFIX)).collect();
    names.sort();
    names
}

async fn classifier(env: &common::Env, n: usize) -> String {
    for _ in 0..400 {
        if let Some(name) = classifiers(env).get(n - 1) {
            return name.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the reply was not classified {n} times");
}

fn question(env: &common::Env, classifier: &str) {
    let answer = json!({"items": [{"kind": "question", "text": "Déployer en prod maintenant ?", "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "open"}]});
    say(env, classifier, &answer.to_string());
}

fn nothing(env: &common::Env, classifier: &str) {
    say(env, classifier, &json!({"items": []}).to_string());
}

async fn items(env: &common::Env, t: i64) -> Vec<Value> {
    let (_, list) = env.call("GET", "/api/items", None).await;
    list.as_array().unwrap().iter().filter(|i| i["thread_id"] == t).cloned().collect()
}

async fn rows(env: &common::Env) -> Vec<Check> {
    checks_q::all(&env.state.pool).await.unwrap()
}

async fn wait_rows(env: &common::Env, n: usize) -> Vec<Check> {
    for _ in 0..400 {
        let list = rows(env).await;
        if list.len() == n {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never {n} rows: {:?}", rows(env).await);
}

async fn last_reply_id(env: &common::Env, t: i64, text: &str) -> i64 {
    for _ in 0..400 {
        if let Some(e) = env.events(t).await.iter().rev().find(|e| e["kind"] == "assistant_text")
            && e.to_string().contains(&text[..10])
        {
            return e["id"].as_i64().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the reply of thread {t} was never stored");
}

async fn auto_items(env: &common::Env, t: i64, arg: &str) {
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "auto-items", "arg": arg}))).await;
    assert_eq!(s, 200, "{v}");
}

/// A thread with a stored final reply that no classifier ever saw, and the check a restart would leave for it.
async fn unchecked(env: &common::Env, name: &str) -> (String, Check) {
    let started = nier::db::now_ms();
    let (t, worker) = busy(env, name).await;
    auto_items(env, t, "off").await;
    say(env, &worker, REPLY);
    let event_id = last_reply_id(env, t, REPLY).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(classifiers(env).is_empty());
    auto_items(env, t, "on").await;
    (worker, Check { thread_id: t, event_id, reply: REPLY.into(), turn_started: started })
}

#[tokio::test]
async fn a_check_in_progress_has_its_row_until_the_classifier_answers() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    say(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    let event_id = last_reply_id(&env, t, REPLY).await;
    let row = rows(&env).await;
    assert_eq!(row.iter().map(|c| (c.thread_id, c.event_id, c.reply.as_str())).collect::<Vec<_>>(), [(t, event_id, REPLY)]);
    question(&env, &name);
    wait_rows(&env, 0).await;
    assert_eq!(items(&env, t).await.len(), 1);
}

#[tokio::test]
async fn a_check_a_restart_cut_off_is_done_again_and_makes_its_item_once() {
    let env = auto_env().await;
    let (_, check) = unchecked(&env, "job").await;
    checks_q::save(&env.state.pool, &check).await.unwrap();
    resume(&env.state, cut_off(&env.state).await.unwrap());
    let name = classifier(&env, 1).await;
    question(&env, &name);
    wait_rows(&env, 0).await;
    let list = items(&env, check.thread_id).await;
    assert_eq!((list.len(), list[0]["event_id"].as_i64()), (1, Some(check.event_id)));
    assert_eq!(classifiers(&env).len(), 1);
}

#[tokio::test]
async fn a_row_whose_thread_has_a_newer_reply_is_dropped() {
    let env = auto_env().await;
    let (worker, check) = unchecked(&env, "job").await;
    let t = check.thread_id;
    auto_items(&env, t, "off").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "and then?"}))).await;
    env.wait_sent(&worker, 3).await;
    say(&env, &worker, NEWER);
    last_reply_id(&env, t, NEWER).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    auto_items(&env, t, "on").await;
    checks_q::save(&env.state.pool, &check).await.unwrap();
    resume(&env.state, cut_off(&env.state).await.unwrap());
    wait_rows(&env, 0).await;
    assert!(classifiers(&env).is_empty() && items(&env, t).await.is_empty());
}

#[tokio::test]
async fn a_row_the_person_already_answered_is_dropped() {
    let env = auto_env().await;
    let (worker, check) = unchecked(&env, "job").await;
    let t = check.thread_id;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "yes, go"}))).await;
    env.wait_sent(&worker, 3).await;
    checks_q::save(&env.state.pool, &check).await.unwrap();
    resume(&env.state, cut_off(&env.state).await.unwrap());
    wait_rows(&env, 0).await;
    assert!(classifiers(&env).is_empty() && items(&env, t).await.is_empty());
}

#[tokio::test]
async fn a_reply_the_classifier_finds_nothing_in_leaves_no_row_and_no_item() {
    let env = auto_env().await;
    let (_, check) = unchecked(&env, "job").await;
    checks_q::save(&env.state.pool, &check).await.unwrap();
    resume(&env.state, cut_off(&env.state).await.unwrap());
    let name = classifier(&env, 1).await;
    nothing(&env, &name);
    wait_rows(&env, 0).await;
    assert!(items(&env, check.thread_id).await.is_empty());
}

#[tokio::test]
async fn a_newer_check_replaces_the_row_and_the_older_one_finishing_leaves_it() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    say(&env, &worker, REPLY);
    let older = classifier(&env, 1).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "and then?"}))).await;
    env.wait_sent(&worker, 3).await;
    say(&env, &worker, NEWER);
    let newer = classifier(&env, 2).await;
    let event_id = last_reply_id(&env, t, NEWER).await;
    assert_eq!(rows(&env).await.iter().map(|c| c.event_id).collect::<Vec<_>>(), [event_id]);
    nothing(&env, &older);
    for _ in 0..400 {
        if !env.engine.live_names().await.contains(&older) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rows(&env).await.iter().map(|c| c.event_id).collect::<Vec<_>>(), [event_id]);
    nothing(&env, &newer);
    wait_rows(&env, 0).await;
}

#[tokio::test]
async fn resume_starts_nothing_when_auto_items_are_off() {
    let env = common::env().await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let t = env.new_thread("job").await;
    let check = Check { thread_id: t, event_id: 1, reply: REPLY.into(), turn_started: 0 };
    checks_q::save(&env.state.pool, &check).await.unwrap();
    resume(&env.state, cut_off(&env.state).await.unwrap());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(classifiers(&env).is_empty());
    assert_eq!(rows(&env).await, [check]);
}

#[tokio::test]
async fn every_row_left_is_handled() {
    let env = auto_env().await;
    let (_, first) = unchecked(&env, "one").await;
    let (_, second) = unchecked(&env, "two").await;
    checks_q::save(&env.state.pool, &first).await.unwrap();
    checks_q::save(&env.state.pool, &second).await.unwrap();
    resume(&env.state, cut_off(&env.state).await.unwrap());
    let name = classifier(&env, 1).await;
    question(&env, &name);
    let name = classifier(&env, 2).await;
    question(&env, &name);
    wait_rows(&env, 0).await;
    assert_eq!((items(&env, first.thread_id).await.len(), items(&env, second.thread_id).await.len()), (1, 1));
}
