mod common;
use nier::db::items::{NewItem, Owner};
use nier::services::items;
use serde_json::{Value, json};

async fn topic_of(env: &common::Env, thread: i64) -> i64 {
    nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id
}

async fn item(env: &common::Env, kind: &str, topic: i64, text: &str, owner: Owner, choices: Option<Value>) -> i64 {
    let n = NewItem { kind: kind.into(), short: text.into(), text: text.into(), topic_id: Some(topic), allow_other: true, owner, choices_json: choices.map(|c| c.to_string()), ..Default::default() };
    items::create(&env.state, n).await.unwrap().id
}

async fn sql(env: &common::Env, query: &'static str, ids: &[i64]) {
    let mut q = sqlx::query(query);
    for id in ids {
        q = q.bind(*id);
    }
    q.execute(&env.state.pool).await.unwrap();
}

async fn task(env: &common::Env, topic: i64, text: &str, after: &[i64]) -> i64 {
    let id = item(env, "later", topic, text, Owner::Agent, None).await;
    for before in after {
        sql(env, "INSERT INTO item_links (item_id, after_id) VALUES (?, ?)", &[id, *before]).await;
    }
    id
}

async fn map(env: &common::Env, topic: Option<i64>) -> Vec<Value> {
    let path = topic.map_or("/api/roadmap".to_string(), |t| format!("/api/roadmap?topic={t}"));
    let (status, body) = env.call("GET", &path, None).await;
    assert!(status.is_success(), "{status} {body}");
    body["chapters"].as_array().unwrap().clone()
}

fn node<'a>(chapter: &'a Value, id: &str) -> &'a Value {
    let all = chapter["nodes"].as_array().unwrap().iter().chain(chapter["loose"].as_array().unwrap());
    all.clone().find(|n| n["id"] == id).unwrap_or_else(|| panic!("no node {id} in {chapter}"))
}

fn ids(list: &Value) -> Vec<&str> {
    list.as_array().unwrap().iter().map(|n| n["id"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn uc_roadmap_4_a_chapter_holds_the_chain_its_gate_and_the_loose_tasks() {
    let env = common::env().await;
    let topic = topic_of(&env, env.new_thread("alpha").await).await;
    let a = task(&env, topic, "measure", &[]).await;
    let b = task(&env, topic, "build", &[a]).await;
    let dated = task(&env, topic, "renew", &[b]).await;
    let alone = task(&env, topic, "tidy", &[]).await;
    sql(&env, "UPDATE items SET task_state = 'run', progress = 2 WHERE id = ?", &[a]).await;
    sql(&env, "UPDATE items SET not_before = 4102444800000 WHERE id = ?", &[dated]).await;
    let chapters = map(&env, None).await;
    let c = &chapters[0];
    assert_eq!((c["topic_id"].as_i64(), c["done"].as_i64(), c["total"].as_i64()), (Some(topic), Some(0), Some(4)));
    assert_eq!(ids(&c["loose"]), [format!("task:{alone}")]);
    let run = node(c, &format!("task:{a}"));
    assert_eq!((run["state"].as_str(), run["sub"].as_str(), run["kind"].as_str(), run["item_id"].as_i64()), (Some("run"), Some("2/5"), Some("task"), Some(a)));
    assert_eq!(node(c, &format!("task:{b}"))["after"], json!([format!("task:{a}")]));
    assert_eq!(node(c, &format!("task:{b}"))["state"], "lock");
    let gate = node(c, &format!("gate:{dated}"));
    assert_eq!((gate["kind"].as_str(), gate["state"].as_str(), gate["at"].as_i64()), (Some("gate"), Some("gate"), Some(4102444800000)));
    assert_eq!(gate["after"], json!([format!("task:{b}")]));
    let later = node(c, &format!("task:{dated}"));
    assert_eq!((later["after"].clone(), later["state"].as_str(), later["at"].as_i64()), (json!([format!("gate:{dated}")]), Some("lock"), Some(4102444800000)));
}

#[tokio::test]
async fn uc_roadmap_10_an_answered_choice_forks_and_an_open_question_waits_for_the_user() {
    let env = common::env().await;
    let topic = topic_of(&env, env.new_thread("alpha").await).await;
    let choices = json!([{"id": "a", "label": "Calendar"}, {"id": "b", "label": "Chains"}, {"id": "c", "label": "Cards"}]);
    let design = item(&env, "question", topic, "which design", Owner::Person, Some(choices)).await;
    let build = task(&env, topic, "build", &[design]).await;
    let open = item(&env, "question", topic, "which colour", Owner::Person, None).await;
    let paint = task(&env, topic, "paint", &[open]).await;
    let c = &map(&env, Some(topic)).await[0];
    assert_eq!(node(c, &format!("q:{design}"))["state"], "you");
    assert_eq!(node(c, &format!("task:{build}"))["after"], json!([format!("q:{design}")]));
    sql(&env, "UPDATE items SET state = 'closed', choice = 'b', updated = 1 WHERE id = ?", &[design]).await;
    let c = &map(&env, Some(topic)).await[0];
    assert_eq!(node(c, &format!("q:{design}"))["state"], "done");
    let taken = node(c, &format!("opt:{design}:2"));
    assert_eq!((taken["text"].as_str(), taken["state"].as_str(), taken["kind"].as_str()), (Some("Chains"), Some("done"), Some("option")));
    let left = node(c, &format!("opt:{design}:others"));
    assert_eq!((left["text"].as_str(), left["state"].as_str(), left["after"].clone()), (Some("Calendar, Cards"), Some("skip"), json!([format!("q:{design}")])));
    assert_eq!(node(c, &format!("task:{build}"))["after"], json!([format!("opt:{design}:2")]));
    assert_eq!(node(c, &format!("task:{build}"))["state"], "ready");
    assert_eq!(node(c, &format!("task:{paint}"))["state"], "lock");
    assert_eq!((c["done"].as_i64(), c["total"].as_i64()), (Some(0), Some(2)));
}

#[tokio::test]
async fn uc_roadmap_11_another_topic_is_shown_but_not_counted_and_old_loose_work_is_left_out() {
    let env = common::env().await;
    let topic = topic_of(&env, env.new_thread("alpha").await).await;
    let other = topic_of(&env, env.new_thread("beta").await).await;
    let first = task(&env, other, "over there", &[]).await;
    task(&env, other, "behind it", &[first]).await;
    let here = task(&env, topic, "here", &[first]).await;
    let old = task(&env, topic, "long ago", &[]).await;
    let new = task(&env, topic, "just now", &[]).await;
    sql(&env, "UPDATE items SET state = 'closed', updated = 1 WHERE id = ?", &[old]).await;
    sql(&env, "UPDATE items SET state = 'closed', updated = 9999999999999 WHERE id = ?", &[new]).await;
    let c = &map(&env, Some(topic)).await[0];
    let foreign = node(c, &format!("task:{first}"));
    assert_eq!((foreign["topic_id"].as_i64(), foreign["after"].clone()), (Some(other), json!([])));
    assert!(foreign["sub"].is_string(), "{foreign}");
    assert_eq!(c["nodes"].as_array().unwrap().len(), 3, "{c}");
    assert_eq!(node(c, &format!("task:{new}"))["state"], "done");
    assert_eq!((c["done"].as_i64(), c["total"].as_i64()), (Some(1), Some(2)));
    assert!(c["nodes"].as_array().unwrap().iter().any(|n| n["id"] == format!("task:{here}")));
}

#[tokio::test]
async fn private_topics_and_unknown_ones_are_not_in_the_full_map() {
    let env = common::env().await;
    let topic = topic_of(&env, env.new_thread("alpha").await).await;
    task(&env, topic, "secret", &[]).await;
    assert_eq!(map(&env, None).await.len(), 1);
    sql(&env, "UPDATE topics SET private = 1 WHERE id = ?", &[topic]).await;
    assert_eq!(map(&env, None).await.len(), 0);
    assert_eq!(map(&env, Some(topic)).await[0]["loose"].as_array().unwrap().len(), 1);
    let (status, _) = env.call("GET", "/api/roadmap?topic=9999", None).await;
    assert_eq!(status.as_u16(), 404);
}

#[tokio::test]
async fn a_question_asked_while_a_task_ran_hangs_on_it() {
    let env = common::env().await;
    let topic = topic_of(&env, env.new_thread("alpha").await).await;
    let work = task(&env, topic, "work", &[]).await;
    let asked = item(&env, "question", topic, "which size", Owner::Person, None).await;
    sql(&env, "UPDATE items SET during_item = ? WHERE id = ?", &[work, asked]).await;
    let c = &map(&env, Some(topic)).await[0];
    assert_eq!(node(c, &format!("q:{asked}"))["after"], json!([format!("task:{work}")]));
    assert_eq!(node(c, &format!("q:{asked}"))["state"], "you");
    assert_eq!(c["loose"], json!([]));
}
