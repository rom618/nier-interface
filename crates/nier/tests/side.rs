mod common;
use nier::engine::Engine;
use serde_json::json;

async fn warm(env: &common::Env, name: &str) -> i64 {
    let t = env.new_thread(name).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "my cat is Miso"}))).await;
    let sent = env.wait_events(t, 2).await.iter().find(|e| e["kind"] == "user_text").unwrap()["id"].as_i64().unwrap();
    env.wait_delivery(t, sent, "delivered").await;
    t
}

fn side_worker(env: &common::Env) -> String {
    env.engine.names().into_iter().find(|n| n.starts_with(nier::services::side::SIDE_PREFIX)).expect("a side worker was started")
}

#[tokio::test]
async fn btw_forks_an_interactive_throwaway_worker_and_stops_it() {
    let env = common::env().await;
    let t = warm(&env, "job").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/btw"), Some(json!({"question": "-what is my cat's name?"}))).await;
    assert_eq!(s, 200, "{v}");
    let answer = v["answer"].as_str().unwrap();
    assert!(answer.starts_with("echo: [side question ") && answer.ends_with("] -what is my cat's name?"), "{answer}");
    let name = side_worker(&env);
    let spec = env.engine.spec(&name).unwrap();
    assert_eq!(spec.resume, Some(nier::engine::Resume { session: "session-nier-1".into(), fork: true }));
    assert!(spec.ephemeral);
    assert_eq!(spec.model, "opus");
    assert!(spec.bootstrap.as_deref().unwrap().ends_with("-what is my cat's name?"));
    assert_eq!(spec.cwd.canonicalize().unwrap(), env.topic_folder("job").await.canonicalize().unwrap());
    assert!(!env.engine.live_names().await.contains(&name), "the fork is stopped after the answer");
    assert!(!spec.settings_dir.exists());
    let (origin, thread): (String, i64) = sqlx::query_as("SELECT origin, thread_id FROM transcripts WHERE session_id = ?").bind(format!("fork-{name}")).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!((origin.as_str(), thread), ("nier", t), "the fork is Nier's own session, never imported as a terminal one");
}

#[tokio::test]
async fn btw_answer_is_not_in_the_conversation() {
    let env = common::env().await;
    let t = warm(&env, "job").await;
    let before = env.events(t).await;
    let sent_before = env.engine.sent("nier-1");
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/btw"), Some(json!({"question": "name?"}))).await;
    assert_eq!(s, 200);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(env.events(t).await, before);
    assert_eq!(env.engine.sent("nier-1"), sent_before);
    assert!(env.state.workers.get(t).is_some_and(|r| r.handle.name == "nier-1"));
}

#[tokio::test]
async fn btw_errors_are_409_without_a_session_and_without_fork_504_on_timeout() {
    let env = common::env_with(|c| c.side_timeout_ms = 200).await;
    let cold = env.new_thread("cold").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{cold}/btw"), Some(json!({"question": "x"}))).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("no session yet")));
    let (s, _) = env.call("POST", "/api/threads/999/btw", Some(json!({"question": "x"}))).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("POST", &format!("/api/threads/{cold}/btw"), Some(json!({"question": "  "}))).await;
    assert_eq!(s, 400);
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "pied", "kind": "task"}))).await;
    let pi = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{pi}/engine"), Some(json!({"engine": "pi"}))).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{pi}/btw"), Some(json!({"question": "x"}))).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("pi has no side questions")));
    let t = warm(&env, "job").await;
    env.engine.set_silent(true);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/btw"), Some(json!({"question": "slow"}))).await;
    assert_eq!(s, 504, "{v}");
    assert!(v["error"].as_str().unwrap().contains("took longer than"));
    assert!(!env.engine.live_names().await.contains(&side_worker(&env)), "a timed out fork is stopped too");
}

#[tokio::test]
async fn the_sweep_leaves_a_side_question_in_flight_alone() {
    let env = common::env().await;
    let spec = nier::engine::WorkerSpec { effort: None, name: "nier-btw-1-1".into(), cwd: env.dir.path().into(), model: "m".into(), perm_mode: "auto".into(), env: vec![], settings_dir: env.dir.path().join("w"), bootstrap: None, extra_dirs: vec![], allow_rules: vec![], resume: None, ephemeral: true };
    env.engine.start(spec).await.unwrap();
    env.state.workers.hold_side("nier-btw-1-1");
    assert_eq!(nier::services::workers::sweep_once(&env.state, nier::db::now_ms()).await.orphans, 0);
    env.state.workers.release_side("nier-btw-1-1");
    assert_eq!(nier::services::workers::sweep_once(&env.state, nier::db::now_ms()).await.orphans, 1);
}

#[tokio::test]
async fn btw_is_a_native_client_command_not_a_blocked_one() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (_, list) = env.call("GET", &format!("/api/threads/{t}/commands"), None).await;
    let btw = list.as_array().unwrap().iter().find(|c| c["name"] == "btw").unwrap().clone();
    assert_eq!(btw["client"], true);
}
