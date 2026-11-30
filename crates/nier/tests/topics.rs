mod common;
use serde_json::json;

#[tokio::test]
async fn create_list_and_conflict() {
    let env = common::env().await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "Dotfiles", "kind": "area"}))).await;
    assert_eq!(s, 200);
    assert_eq!(t["name"], "Dotfiles");
    assert_eq!(t["threads"].as_array().unwrap().len(), 1);
    assert!(env.state.config.issues_dir.join("dotfiles").is_dir());
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "Dotfiles", "kind": "task"}))).await;
    assert_eq!(s, 409);
    let (s, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(s, 200);
    assert_eq!(list.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn parent_topic_adds_a_thread() {
    let env = common::env().await;
    let (_, area) = env.call("POST", "/api/topics", Some(json!({"name": "kuro", "kind": "area"}))).await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "disk", "kind": "task", "parent_topic": area["id"]}))).await;
    assert_eq!(s, 200);
    assert_eq!(t["threads"].as_array().unwrap().len(), 2);
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "disk", "kind": "task", "parent_topic": area["id"]}))).await;
    assert_eq!(s, 409);
    let (_, task) = env.call("POST", "/api/topics", Some(json!({"name": "t1", "kind": "task"}))).await;
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "x", "kind": "task", "parent_topic": task["id"]}))).await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn import_makes_task_topics_once() {
    let env = common::env().await;
    for name in ["alpha", "beta", "_unfiled"] {
        std::fs::create_dir_all(env.state.config.issues_dir.join(name)).unwrap();
    }
    std::fs::write(env.state.config.issues_dir.join("loose.txt"), "x").unwrap();
    assert_eq!(nier::services::topics::import_folders(&env.state).await.unwrap(), 3);
    assert_eq!(nier::services::topics::import_folders(&env.state).await.unwrap(), 0);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert!(list.iter().all(|t| t["kind"] == "task" && t["threads"].as_array().unwrap().len() == 1));
    assert!(env.state.config.issues_dir.join("alpha").is_dir());
}

#[tokio::test]
async fn pause_done_resume() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let tid = t["threads"][0]["id"].as_i64().unwrap();
    let (s, th) = env.call("POST", &format!("/api/threads/{tid}/pause"), None).await;
    assert_eq!(s, 200);
    assert_eq!(th["state"], "paused");
    let (_, th) = env.call("POST", &format!("/api/threads/{tid}/done"), None).await;
    assert_eq!(th["state"], "done");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["state"], "done");
    let (_, th) = env.call("POST", &format!("/api/threads/{tid}/resume"), None).await;
    assert_eq!(th["state"], "active");
    let (s, _) = env.call("POST", "/api/threads/999/done", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn archive_and_unarchive() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "old", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/topics/{id}/archive"), None).await;
    assert_eq!(s, 200);
    assert_eq!(v["state"], "archived");
    let (_, v) = env.call("POST", &format!("/api/topics/{id}/unarchive"), None).await;
    assert_eq!(v["state"], "active");
    let (s, _) = env.call("POST", "/api/topics/999/archive", None).await;
    assert_eq!(s, 404);
}
