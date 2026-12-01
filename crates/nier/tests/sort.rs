mod common;
use nier::db::workers as workers_q;
use nier::services::conversation::{self, Append};
use nier::services::{buttons, sort};
use serde_json::{Value, json};

async fn fixture() -> common::Env {
    let env = common::env().await;
    let issues = env.state.config.legacy_issues_dir.clone();
    for name in ["alpha", "beta", "gamma", "dotfiles"] {
        std::fs::create_dir_all(issues.join(name)).unwrap();
    }
    std::fs::write(issues.join("alpha/README.md"), "# Alpha\nbuilds the widget").unwrap();
    std::fs::write(issues.join("beta/HANDOFF.md"), "next: ship beta").unwrap();
    let docs = env.state.config.docs_repos[0].clone();
    std::fs::create_dir_all(docs.join("topics")).unwrap();
    std::fs::write(docs.join("topics/beta-page.md"), format!("---\nname: beta-page\nsummary: the beta story\nfolder: {}\n---\n# Beta\n", issues.join("beta").display())).unwrap();
    let proj = nier::engine::claude_code::transcript::project_dir(&env.state.config.claude_projects_dir, &issues.join("alpha"));
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("s1.jsonl"), format!("{}\n{}\n", json!({"type": "user", "uuid": "u", "message": {"content": "please build the widget"}}), json!({"type": "assistant", "uuid": "a", "message": {"id": "m", "content": [{"type": "text", "text": "ok"}]}}))).unwrap();
    nier::services::migrate::import_folders(&env.state).await.unwrap();
    env
}

async fn press(env: &common::Env, run_topic_thread: i64, folder: &str, action: &str, target: Option<&str>, reason: &str) -> Result<Value, nier::error::ServiceError> {
    let worker = workers_q::live_for_thread(&env.state.pool, run_topic_thread).await.unwrap().unwrap();
    let mut data = json!({"folder": folder, "action": action});
    if let Some(t) = target {
        data["target"] = json!(t);
    }
    buttons::press(&env.state, &worker, "propose-sort", reason, Some(data)).await
}

async fn start(env: &common::Env) -> (i64, i64) {
    let (s, run) = env.call("POST", "/api/sort/propose", None).await;
    assert_eq!(s, 200, "{run}");
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let scratch = topics.as_array().unwrap().iter().find(|t| t["id"] == run["topic_id"]).unwrap().clone();
    (run["id"].as_i64().unwrap(), scratch["threads"][0]["id"].as_i64().unwrap())
}

fn topic_id(topics: &Value, name: &str) -> i64 {
    topics.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["id"].as_i64().unwrap()
}

#[tokio::test]
async fn propose_builds_inputs_and_starts_one_opus_worker_in_a_scratch_topic() {
    let env = fixture().await;
    let (run, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let scratch = topics.as_array().unwrap().iter().find(|t| t["name"].as_str().unwrap().starts_with("sort-")).unwrap();
    let folder = std::path::PathBuf::from(scratch["folder"].as_str().unwrap());
    let index: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("tmp/inputs/index.json")).unwrap()).unwrap();
    let names: Vec<_> = index.as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["alpha", "beta", "dotfiles", "gamma"]);
    let alpha: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("tmp/inputs/alpha.json")).unwrap()).unwrap();
    assert!(alpha["readme"].as_str().unwrap().contains("builds the widget"));
    assert_eq!(alpha["first_user_messages"], json!(["please build the widget"]));
    let beta: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("tmp/inputs/beta.json")).unwrap()).unwrap();
    assert_eq!(beta["handoff"], "next: ship beta");
    assert_eq!(beta["topic_pages"][0]["summary"], "the beta story");
    assert_eq!(env.engine.names().len(), 1);
    let spec = env.engine.spec("nier-1").unwrap();
    assert_eq!(spec.model, "opus");
    let sent = env.engine.sent("nier-1");
    assert!(sent[1].contains("propose-sort") && sent[1].contains("4 folders"));
    let (s, _) = env.call("POST", "/api/sort/propose", None).await;
    assert_eq!(s, 409);
    let _ = (run, thread);
}

#[tokio::test]
async fn proposals_are_recorded_validated_listed_and_the_run_ends_with_done() {
    let env = fixture().await;
    let (run, thread) = start(&env).await;
    press(&env, thread, "dotfiles", "area", None, "recurring").await.unwrap();
    press(&env, thread, "beta", "thread_of", Some("dotfiles"), "belongs to dotfiles").await.unwrap();
    press(&env, thread, "beta", "thread_of", Some("dotfiles"), "belongs, said twice").await.unwrap();
    assert!(press(&env, thread, "nope", "task", None, "x").await.is_err());
    assert!(press(&env, thread, "gamma", "merge_into", None, "x").await.is_err());
    assert!(press(&env, thread, "gamma", "explode", None, "x").await.is_err());
    let (_, list) = env.call("GET", "/api/sort/proposals?state=pending", None).await;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let beta = list.iter().find(|p| p["topic"] == "beta").unwrap();
    assert_eq!((beta["action"].as_str(), beta["target"].as_str(), beta["reason"].as_str()), (Some("thread_of"), Some("dotfiles"), Some("belongs, said twice")));
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    buttons::press(&env.state, &worker, "done", "all sorted", None).await.unwrap();
    let (_, runs) = env.call("GET", "/api/sort/runs", None).await;
    assert_eq!(runs[0]["id"], run);
    assert_eq!(runs[0]["state"], "done");
    let (s, _) = env.call("POST", "/api/sort/propose", None).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn accepting_applies_kind_thread_move_archive_and_records_a_folder_follow_up() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let (dot, beta, gamma, alpha) = (topic_id(&topics, "dotfiles"), topic_id(&topics, "beta"), topic_id(&topics, "gamma"), topic_id(&topics, "alpha"));
    let beta_thread = topics.as_array().unwrap().iter().find(|t| t["id"] == beta).unwrap()["threads"][0]["id"].as_i64().unwrap();
    conversation::append(&env.state, Append { thread_id: beta_thread, kind: "user_text", role: "user", body: json!({"text": "remember the beta secret"}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    press(&env, thread, "dotfiles", "area", None, "recurring").await.unwrap();
    press(&env, thread, "beta", "thread_of", Some("dotfiles"), "belongs").await.unwrap();
    press(&env, thread, "gamma", "archive", None, "finished").await.unwrap();
    press(&env, thread, "alpha", "rename", Some("widget-builder"), "better name").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals", None).await;
    let id_of = |t: &str| props.as_array().unwrap().iter().find(|p| p["topic"] == t).unwrap()["id"].as_i64().unwrap();

    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("beta")), None).await;
    assert_eq!(s, 400);
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("dotfiles")), None).await;
    assert_eq!((s.as_u16(), v["state"].as_str()), (200, Some("accepted")));
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == dot).unwrap()["kind"], "area");
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("beta")), None).await;
    assert_eq!(s, 200, "{v}");
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let dot_view = topics.as_array().unwrap().iter().find(|t| t["id"] == dot).unwrap();
    assert_eq!(dot_view["threads"].as_array().unwrap().len(), 2);
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == beta).unwrap()["state"], "archived");
    let (_, hits) = env.call("GET", "/api/search?q=secret", None).await;
    assert_eq!(hits[0]["topic_id"], dot);
    let (_, items) = env.call("GET", &format!("/api/items?topic={dot}"), None).await;
    assert!(items[0]["text"].as_str().unwrap().contains("by hand"));

    env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("gamma")), None).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == gamma).unwrap()["state"], "archived");

    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("alpha")), Some(json!({"target": "dotfiles"}))).await;
    assert_eq!(s, 409);
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("alpha")), Some(json!({"target": "widgets"}))).await;
    assert_eq!((s.as_u16(), v["target"].as_str()), (200, Some("widgets")));
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == alpha).unwrap()["name"], "widgets");
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == alpha).unwrap()["folder"], env.state.config.legacy_issues_dir.join("alpha").to_string_lossy().as_ref());
    assert!(env.state.config.legacy_issues_dir.join("alpha").is_dir());
    assert!(!env.state.config.legacy_issues_dir.join("widgets").exists());
    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("alpha")), None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn merge_unifies_conversations_by_time_and_edits_can_change_the_action() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let thread_of = |name: &str| topics.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["threads"][0]["id"].as_i64().unwrap();
    let (a, b) = (thread_of("alpha"), thread_of("beta"));
    for (t, text, ts) in [(a, "a-first", 1000), (b, "b-second", 2000), (a, "a-third", 3000), (b, "b-fourth", 4000)] {
        conversation::append(&env.state, Append { thread_id: t, kind: "user_text", role: "user", body: json!({"text": text}), internal: false, source_uuid: None, ts: Some(ts) }).await.unwrap();
    }
    press(&env, thread, "beta", "task", None, "x").await.unwrap();
    press(&env, thread, "gamma", "task", None, "x").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals", None).await;
    let beta = props.as_array().unwrap().iter().find(|p| p["topic"] == "beta").unwrap()["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{beta}/accept"), Some(json!({"action": "merge_into", "target": "alpha"}))).await;
    assert_eq!(s, 200, "{v}");
    let events = env.events(a).await;
    let texts: Vec<_> = events.iter().map(|e| e["body"]["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["a-first", "b-second", "a-third", "b-fourth"]);
    let seqs: Vec<_> = events.iter().map(|e| e["seq"].as_i64().unwrap()).collect();
    assert_eq!(seqs, [1, 2, 3, 4]);
    assert!(env.events(b).await.is_empty());
    let (_, hits) = env.call("GET", "/api/search?q=b-second", None).await;
    assert_eq!(hits[0]["thread_id"], a);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list.as_array().unwrap().iter().find(|t| t["name"] == "beta").unwrap()["state"], "archived");
    let gamma = props.as_array().unwrap().iter().find(|p| p["topic"] == "gamma").unwrap()["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{gamma}/refuse"), None).await;
    assert_eq!((s.as_u16(), v["state"].as_str()), (200, Some("refused")));
    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{gamma}/accept"), None).await;
    assert_eq!(s, 409);
    let (s, _) = env.call("POST", "/api/sort/proposals/999/refuse", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn busy_workers_block_a_merge() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let alpha_thread = topics.as_array().unwrap().iter().find(|t| t["name"] == "alpha").unwrap()["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{alpha_thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(alpha_thread, 2).await;
    env.state.workers.get(alpha_thread).unwrap().status.lock().unwrap().working = true;
    press(&env, thread, "alpha", "merge_into", Some("beta"), "x").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals", None).await;
    let id = props[0]["id"].as_i64().unwrap();
    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{id}/accept"), None).await;
    assert_eq!(s, 409);
    let (_, still) = env.call("GET", "/api/sort/proposals?state=pending", None).await;
    assert_eq!(still.as_array().unwrap().len(), 1);
    let _ = sort::ACTIONS;
}
