mod common;
use nier::engine::{Engine, EngineEventKind};
use nier::services::auto_items::PREFIX;
use serde_json::{Value, json};
use std::time::Duration;

const REPLY: &str = "C'est corrigé et testé.\n\nTu veux que je déploie en prod maintenant ? Oui ou non.\nIl te reste à prévenir Mathieu.";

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

fn end_turn(env: &common::Env, worker: &str, text: &str) {
    env.engine.push(worker, EngineEventKind::AssistantText { text: text.into(), message_id: Some("m-final".into()), stop_reason: Some("end_turn".into()) });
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

fn haiku_says(env: &common::Env, worker: &str, answer: Value) {
    env.engine.push(worker, EngineEventKind::AssistantText { text: answer.to_string(), message_id: Some("h1".into()), stop_reason: Some("end_turn".into()) });
    env.engine.push(worker, EngineEventKind::TurnEnd);
}

async fn items(env: &common::Env, t: i64) -> Vec<Value> {
    let (_, list) = env.call("GET", "/api/items", None).await;
    list.as_array().unwrap().iter().filter(|i| i["thread_id"] == t).cloned().collect()
}

async fn wait_items(env: &common::Env, t: i64, n: usize) -> Vec<Value> {
    for _ in 0..400 {
        let list = items(env, t).await;
        if list.len() >= n {
            return list;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("thread {t} never had {n} items: {:?}", items(env, t).await);
}

async fn classifier_done(env: &common::Env, name: &str) {
    for _ in 0..400 {
        if !env.engine.live_names().await.contains(&name.to_string()) {
            tokio::time::sleep(Duration::from_millis(50)).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{name} was never stopped");
}

#[tokio::test]
async fn a_question_left_in_the_reply_becomes_an_item_an_action_does_not_and_the_answer_goes_to_the_session() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    let spec = env.engine.spec(&name).unwrap();
    assert_eq!((spec.model.as_str(), spec.ephemeral, spec.resume.is_none()), ("haiku", true, true));
    let prompt = spec.bootstrap.unwrap();
    assert!(prompt.starts_with(nier::engine::APP_LABEL), "the question is pasted, not typed");
    assert!(prompt.contains(REPLY) && prompt.contains("Open items of this conversation:\n(none)"), "{prompt}");
    haiku_says(
        &env,
        &name,
        json!({"items": [
            {"kind": "question", "text": "Déployer en prod maintenant ?", "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "yes_no", "choices": ["Oui", "Non"]},
            {"kind": "todo", "text": "Prévenir Mathieu", "quote": "Il te reste à prévenir Mathieu."},
        ]}),
    );
    wait_items(&env, t, 1).await;
    classifier_done(&env, &name).await;
    let list = items(&env, t).await;
    assert_eq!(list.len(), 1, "the action stays in the reply");
    let final_event = env.events(t).await.into_iter().rev().find(|e| e["kind"] == "assistant_text").unwrap()["id"].clone();
    let q = list.iter().find(|i| i["kind"] == "question").unwrap();
    assert_eq!((q["text"].as_str(), q["blocking"].as_bool(), q["origin"].as_str()), (Some("Déployer en prod maintenant ?"), Some(true), Some("auto")));
    assert_eq!((q["body"].as_str(), &q["event_id"]), (Some("Tu veux que je déploie en prod maintenant ?"), &final_event));
    assert_eq!(q["choices"], json!([{"id": "Oui", "label": "Oui"}, {"id": "Non", "label": "Non"}]));

    let id = q["id"].as_i64().unwrap();
    let before = env.engine.sent(&worker).len();
    let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "Oui"}))).await;
    assert_eq!(s, 200, "{v}");
    let sent = env.wait_sent(&worker, before + 1).await;
    assert!(sent.last().unwrap().contains(&format!("Item #{id}: Oui")), "{sent:?}");
}

#[tokio::test]
async fn the_text_of_an_item_is_never_cut() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    let long = format!("Tu veux que je déploie {} ?", "en prod maintenant ".repeat(10).trim_end());
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": long, "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "open"}]}));
    let list = wait_items(&env, t, 1).await;
    assert_eq!(list[0]["text"].as_str(), Some(long.as_str()));
    assert_eq!(list[0]["short"].as_str(), Some(nier::services::items::short_of(&long).as_str()));
    assert!(long.chars().count() > 120);
}

#[tokio::test]
async fn a_yes_no_question_gets_two_buttons_and_other_and_a_badly_typed_one_is_dropped() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    haiku_says(
        &env,
        &name,
        json!({"items": [
            {"kind": "question", "text": "Déployer en prod maintenant ?", "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "yes_no", "choices": ["Oui", "Non"]},
            {"kind": "question", "text": "Quand ?", "quote": "Options : A) oui, B) non, C) demain.", "answer": "options", "choices": ["Demain"]},
            {"kind": "todo", "text": "Prévenir Mathieu", "quote": "Il te reste à prévenir Mathieu."},
        ]}),
    );
    let list = wait_items(&env, t, 1).await;
    classifier_done(&env, &name).await;
    assert_eq!(items(&env, t).await.len(), 1);
    let q = list.iter().find(|i| i["kind"] == "question").unwrap();
    assert_eq!(q["choices"].as_array().unwrap().len(), 2);
    assert_eq!(q["allow_other"], json!(true));
    assert!(list.iter().all(|i| i["text"] != "Quand ?"));
}

#[tokio::test]
async fn what_an_open_item_already_covers_is_not_made_twice() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic_id = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let open = nier::db::items::insert(
        &env.state.pool,
        &nier::db::items::NewItem { kind: "later".into(), text: "Déployer  en prod ?".into(), short: "Déployer en prod ?".into(), topic_id: Some(topic_id), thread_id: Some(t), ..Default::default() },
        1,
    )
    .await
    .unwrap();
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    assert!(env.engine.spec(&name).unwrap().bootstrap.unwrap().contains(&format!("- #{} [later] Déployer  en prod ?\n", open.id)), "the open items are listed for Haiku");
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": "déployer en prod ?", "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "open"}]}));
    classifier_done(&env, &name).await;
    assert_eq!(items(&env, t).await.len(), 1, "no second item");
}

#[tokio::test]
async fn an_open_item_of_another_thread_of_the_topic_covers_it_too() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic_id = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let other = nier::db::topics::insert_thread(&env.state.pool, topic_id, None, "other", 0, "claude-code", nier::db::now_ms()).await.unwrap();
    let open = nier::db::items::insert(
        &env.state.pool,
        &nier::db::items::NewItem { kind: "later".into(), text: "Déployer  en prod ?".into(), short: "Déployer en prod ?".into(), topic_id: Some(topic_id), thread_id: Some(other.id), ..Default::default() },
        nier::db::now_ms(),
    )
    .await
    .unwrap();
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    assert!(env.engine.spec(&name).unwrap().bootstrap.unwrap().contains(&format!("- #{} [later] Déployer  en prod ?\n", open.id)), "the topic's open items are listed for Haiku");
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": "déployer en prod ?", "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "open"}]}));
    classifier_done(&env, &name).await;
    assert_eq!(items(&env, t).await.len(), 0, "nothing new in this thread");
    assert_eq!(items(&env, other.id).await.len(), 1);
}

#[tokio::test]
async fn small_talk_a_pressed_button_chat_and_a_topic_turned_off_make_nothing() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, "Avec plaisir, bonne soirée !");
    let name = classifier(&env, 1).await;
    haiku_says(&env, &name, json!({"items": []}));
    classifier_done(&env, &name).await;
    assert!(items(&env, t).await.is_empty());

    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "note it"}))).await;
    env.wait_sent(&worker, 3).await;
    env.engine.push(&worker, EngineEventKind::ToolCall { id: "c1".into(), name: "mcp__nier__signal".into(), input: json!({"verb": "todo-for-you", "text": "Prévenir Mathieu"}) });
    env.engine.push(&worker, EngineEventKind::ToolResult { tool_use_id: "c1".into(), content: "{\"shown\": true}".into(), is_error: false });
    end_turn(&env, &worker, "C'est noté dans tes items. Il te reste à prévenir Mathieu.");

    let (s, v) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "auto-items", "arg": "off"}))).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["note"].as_str().unwrap().contains("/auto-items on"), "{v}");
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "and then?"}))).await;
    env.wait_sent(&worker, 4).await;
    end_turn(&env, &worker, REPLY);

    let (_, chat) = nier::services::topics::chat(&env.state).await.unwrap();
    env.call("POST", &format!("/api/threads/{chat}/messages"), Some(json!({"text": "salut"}))).await;
    let chat_worker = loop {
        if let Some(r) = env.state.workers.get(chat) {
            break r.handle.name.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    env.wait_sent(&chat_worker, 2).await;
    end_turn(&env, &chat_worker, REPLY);

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(classifiers(&env).len(), 1, "only the small talk turn was classified");
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "auto-items", "arg": "on"}))).await;
    assert!(v["note"].as_str().unwrap().contains("/auto-items off"), "{v}");
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "auto-items", "arg": "maybe"}))).await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn an_announcement_the_classifier_finds_nothing_in_leaves_the_thread_on_your_turn() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    end_turn(&env, &worker, "Tu parlais donc de la base de test.\n\nJe te présente son plan avant de coder, avec ce qu'il aura trouvé sur le serveur de test :\n- quelles bases y sont ;\n- si les copies peuvent les joindre.");
    let name = classifier(&env, 1).await;
    assert!(env.engine.spec(&name).unwrap().bootstrap.unwrap().contains("These are never items: announcements"));
    haiku_says(&env, &name, json!({"items": []}));
    classifier_done(&env, &name).await;
    assert!(items(&env, t).await.is_empty());
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let thread = topics.as_array().unwrap().iter().flat_map(|x| x["threads"].as_array().unwrap().clone()).find(|x| x["id"] == t).unwrap();
    assert_eq!(thread["live"], "your_turn", "{thread}");
}

async fn worker_key_of_thread(env: &common::Env, thread: i64) -> String {
    let id = match nier::db::workers::live_for_thread(&env.state.pool, thread).await.unwrap() {
        Some(w) => w.id,
        None => match nier::db::workers::insert(&env.state.pool, thread, "claude-code", &format!("hash-{thread}"), nier::db::now_ms()).await.unwrap() {
            nier::db::workers::InsertOutcome::Inserted(id) => id,
            nier::db::workers::InsertOutcome::LiveWorkerExists => unreachable!(),
        },
    };
    nier::services::agent_keys::revoke_for_worker(&env.state.pool, id).await.unwrap();
    nier::services::agent_keys::create_for_worker(&env.state.pool, id).await.unwrap()
}

async fn add_item_as(env: &common::Env, key: &str, topic_name: &str) {
    let auth = format!("Bearer {key}");
    let body = json!({"topic": topic_name, "kind": "later", "text": "Prévenir Mathieu", "owner": "person"});
    let (s, v) = env.call_with("POST", "/api/agent/items", Some(body), &[("authorization", auth.as_str())]).await;
    assert_eq!(s, 200, "{v}");
}

#[tokio::test]
async fn an_item_made_by_the_threads_own_worker_during_the_turn_stops_the_classifier() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let topic_name = nier::db::topics::get_topic(&env.state.pool, topic).await.unwrap().unwrap().name;
    let key = worker_key_of_thread(&env, t).await;
    add_item_as(&env, &key, &topic_name).await;
    let made = items(&env, t).await;
    assert_eq!(made.len(), 1, "the item carries the worker's thread");
    end_turn(&env, &worker, REPLY);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(classifiers(&env).is_empty(), "no classifier for a turn that already made an item");
}

#[tokio::test]
async fn an_item_made_by_another_thread_of_the_topic_during_the_turn_does_not_stop_the_classifier() {
    let env = auto_env().await;
    let (t, worker) = busy(&env, "job").await;
    let topic = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let topic_name = nier::db::topics::get_topic(&env.state.pool, topic).await.unwrap().unwrap().name;
    let other = nier::db::topics::insert_thread(&env.state.pool, topic, None, "other", 0, "claude-code", nier::db::now_ms()).await.unwrap();
    let key = worker_key_of_thread(&env, other.id).await;
    add_item_as(&env, &key, &topic_name).await;
    assert_eq!(items(&env, other.id).await.len(), 1);
    end_turn(&env, &worker, REPLY);
    let name = classifier(&env, 1).await;
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": "Déployer en prod maintenant ?", "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "yes_no", "choices": ["Oui", "Non"]}]}));
    let list = wait_items(&env, t, 1).await;
    assert_eq!(list[0]["kind"], "question");
}

#[tokio::test]
async fn a_classifier_that_did_not_start_is_retried_once_and_makes_its_items_once() {
    let env = common::env_with(|c| {
        c.auto_items = true;
        c.auto_items_retry_ms = 300;
    })
    .await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (t, worker) = busy(&env, "job").await;
    env.engine.set_not_ready(true);
    end_turn(&env, &worker, REPLY);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(classifiers(&env).is_empty() && items(&env, t).await.is_empty());
    env.engine.set_not_ready(false);
    let name = classifier(&env, 1).await;
    haiku_says(&env, &name, json!({"items": [{"kind": "question", "text": "Déployer en prod maintenant ?", "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "open"}]}));
    wait_items(&env, t, 1).await;
    classifier_done(&env, &name).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!((items(&env, t).await.len(), classifiers(&env).len()), (1, 1));
}

#[tokio::test]
async fn the_retry_does_nothing_when_the_person_wrote_meanwhile() {
    let env = common::env_with(|c| {
        c.auto_items = true;
        c.auto_items_retry_ms = 400;
    })
    .await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (t, worker) = busy(&env, "job").await;
    env.engine.set_not_ready(true);
    end_turn(&env, &worker, REPLY);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let topic = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    nier::db::items::insert(&env.state.pool, &nier::db::items::NewItem { kind: "later".into(), text: "Autre chose".into(), short: "Autre chose".into(), topic_id: Some(topic), thread_id: Some(t), ..Default::default() }, nier::db::now_ms()).await.unwrap();
    env.engine.set_not_ready(false);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(classifiers(&env).is_empty(), "an item made meanwhile stops the retry");
    assert_eq!(items(&env, t).await.len(), 1);
}

#[tokio::test]
async fn a_classifier_that_answers_too_slowly_times_out_in_the_answer_phase_and_a_start_failure_in_the_start_phase() {
    let env = auto_env().await;
    env.engine.set_silent(true);
    let e = nier::services::side::throwaway(&env.state, format!("{PREFIX}9-1"), "haiku", Vec::new(), "q", Duration::from_millis(200)).await.unwrap_err();
    assert!(e.to_string().contains("answer phase"), "{e}");
    env.engine.set_not_ready(true);
    let e = nier::services::side::throwaway(&env.state, format!("{PREFIX}9-2"), "haiku", Vec::new(), "q", Duration::from_millis(200)).await.unwrap_err();
    assert!(matches!(e, nier::error::ServiceError::Timeout(_)) && e.to_string().contains("did not start within 45 s"), "{e}");
}

#[tokio::test]
async fn the_retry_does_nothing_when_a_newer_reply_exists() {
    let env = common::env_with(|c| {
        c.auto_items = true;
        c.auto_items_retry_ms = 600;
    })
    .await;
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let (t, worker) = busy(&env, "job").await;
    env.engine.set_not_ready(true);
    end_turn(&env, &worker, REPLY);
    tokio::time::sleep(Duration::from_millis(100)).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "and then?"}))).await;
    env.wait_sent(&worker, 3).await;
    end_turn(&env, &worker, "Fini, rien d'autre.");
    env.engine.set_not_ready(false);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(items(&env, t).await.is_empty());
    assert!(classifiers(&env).len() <= 1, "only the newer reply may be classified, not the old one again");
}
