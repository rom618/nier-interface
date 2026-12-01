mod common;
use serde_json::json;

#[tokio::test]
async fn uc_open_1_create_makes_the_topic_and_returns_its_folder() {
    let env = common::env().await;
    let (s, v) = env.call("POST", "/api/topics/open", Some(json!({"name": "brand new", "create": true}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["created"], true);
    assert_eq!(v["live_worker"], false);
    let folder = std::path::PathBuf::from(v["folder"].as_str().unwrap());
    assert_eq!(folder, env.state.config.topics_dir.join(v["id"].to_string()));
    assert!(folder.join("in").is_dir() && !folder.join("work").exists());
    let scratch = env.state.config.scratch_dir.join(v["id"].to_string());
    assert!(scratch.join("work").is_dir() && scratch.join("tmp").is_dir() && scratch.join("out").is_dir());
    let (s, again) = env.call("POST", "/api/topics/open", Some(json!({"name": "brand new", "create": true}))).await;
    assert_eq!(s, 200);
    assert_eq!(again["created"], false);
    assert_eq!(again["id"], v["id"]);
}

#[tokio::test]
async fn uc_open_2_unknown_without_create_is_404_and_ambiguous_lists_candidates() {
    let env = common::env().await;
    let (s, _) = env.call("POST", "/api/topics/open", Some(json!({"name": "nothing"}))).await;
    assert_eq!(s, 404);
    env.new_thread("alpha one").await;
    env.new_thread("alpha two").await;
    let (s, v) = env.call("POST", "/api/topics/open", Some(json!({"name": "alpha"}))).await;
    assert_eq!(s, 409);
    let cands = v["candidates"].as_array().unwrap();
    assert_eq!(cands.len(), 2, "{v}");
    let all: String = cands.iter().map(|c| c.as_str().unwrap()).collect::<Vec<_>>().join("|");
    assert!(all.contains("alpha one") && all.contains("alpha two"), "{all}");
    let (s, v) = env.call("POST", "/api/topics/open", Some(json!({"name": "alpha one"}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["created"], false);
    let (s, _) = env.call("POST", "/api/topics/open", Some(json!({"name": "  "}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call_with("POST", "/api/topics/open", Some(json!({"name": "alpha one"})), &[]).await;
    assert_eq!(s, 401);
}

#[tokio::test]
async fn uc_open_3_a_warm_worker_is_reported() {
    let env = common::env().await;
    let thread = env.new_thread("busy topic").await;
    assert!(matches!(nier::db::workers::insert(&env.state.pool, thread, "claude", "h", 1).await.unwrap(), nier::db::workers::InsertOutcome::Inserted(_)));
    let (s, v) = env.call("POST", "/api/topics/open", Some(json!({"name": "busy topic"}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["live_worker"], true);
}
