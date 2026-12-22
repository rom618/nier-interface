mod common;
use nier::db::items::NewItem;
use nier::services::items;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

async fn script_item(env: &common::Env, cmd: &str, sudo: bool) -> (i64, i64) {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let topic = t["id"].as_i64().unwrap();
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let n = NewItem { kind: "script".into(), text: "install".into(), short: "install".into(), topic_id: Some(topic), thread_id: Some(thread), blocking: true, cmd: Some(cmd.into()), sudo, ..Default::default() };
    (items::create(&env.state, n).await.unwrap().id, thread)
}

fn script(dir: &std::path::Path, name: &str, body: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/bash\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().to_string()
}

async fn wait_run(env: &common::Env, id: i64, want: &str) -> serde_json::Value {
    for _ in 0..200 {
        let (_, list) = env.call("GET", "/api/items?all=true", None).await;
        if let Some(i) = list.as_array().unwrap().iter().find(|i| i["id"] == id)
            && i["run"]["state"] == want
            && i["state"] == "closed"
        {
            return i.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("script never reached {want}");
}

#[tokio::test]
async fn failing_script_streams_logs_beside_itself_and_tells_the_agent() {
    let env = common::env().await;
    let sdir = tempfile::tempdir().unwrap();
    let cmd = script(sdir.path(), "setup.sh", "echo first line; echo to-stderr >&2; sleep 0.3; echo last line; exit 3");
    let (id, thread) = script_item(&env, &cmd, false).await;
    let mut rx = env.state.bus.subscribe();
    let (s, v) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 200);
    assert_eq!(v["run"]["state"], "running");
    let done = wait_run(&env, id, "failed").await;
    assert_eq!(done["run"]["exit_code"], 3);
    let lines: Vec<&str> = done["run"]["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert!(lines.contains(&"first line") && lines.contains(&"to-stderr") && lines.contains(&"last line"));
    assert_eq!(done["closed"]["fail"], true);
    let log = sdir.path().join("setup.log");
    assert!(std::fs::read_to_string(&log).unwrap().contains("last line"));
    assert_eq!(done["run"]["log_path"], log.to_string_lossy().as_ref());
    let mut streamed_running = false;
    while let Ok(msg) = rx.try_recv() {
        if let nier::services::stream::StreamMsg::Item(i) = msg
            && i.id == id
            && i.run.as_ref().is_some_and(|r| r.state == "running" && !r.lines.is_empty())
        {
            streamed_running = true;
        }
    }
    assert!(streamed_running);
    let events = env.wait_events(thread, 1).await;
    let results = events.iter().find(|e| e["kind"] == "results").unwrap();
    assert!(results["body"]["text"].as_str().unwrap().contains("exit 3") && results["body"]["text"].as_str().unwrap().contains("setup.log"));
    let sent = env.wait_sent("nier-1", 2).await;
    let report = sent.iter().find(|t| t.contains("setup.log")).unwrap();
    assert!(report.starts_with(&format!("{}\nScripts the user ran from Nier:\n- install: failed (note: exit 3;", nier::engine::APP_LABEL)), "Nier's own report keeps the label: {report}");
    let (s, _) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn successful_script_is_done() {
    let env = common::env().await;
    let sdir = tempfile::tempdir().unwrap();
    let cmd = script(sdir.path(), "ok.sh", "echo fine");
    let (id, _) = script_item(&env, &cmd, false).await;
    env.call("POST", &format!("/api/items/{id}/run"), None).await;
    let done = wait_run(&env, id, "done").await;
    assert_eq!(done["run"]["exit_code"], 0);
    assert_eq!(done["closed"]["fail"], false);
}

#[tokio::test]
async fn refuses_non_scripts_and_sudo_without_agent() {
    let env = common::env_with(|c| c.polkit_agent = Some(false)).await;
    let sdir = tempfile::tempdir().unwrap();
    let cmd = script(sdir.path(), "root.sh", "id");
    let n = NewItem { kind: "script".into(), text: "root".into(), short: "root".into(), blocking: true, cmd: Some(cmd), sudo: true, ..Default::default() };
    let root = items::create(&env.state, n).await.unwrap().id;
    let (s, v) = env.call("POST", &format!("/api/items/{root}/run"), None).await;
    assert_eq!(s, 409);
    assert!(v["error"].as_str().unwrap().contains("polkit"));
    assert!(!sdir.path().join("root.log").exists());
    let n = NewItem { kind: "later".into(), text: "x".into(), short: "x".into(), ..Default::default() };
    let later = items::create(&env.state, n).await.unwrap().id;
    let (s, _) = env.call("POST", &format!("/api/items/{later}/run"), None).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", "/api/items/999/run", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn running_a_script_whose_file_is_gone_closes_it_and_tells_the_agent() {
    let env = common::env().await;
    let (id, thread) = script_item(&env, "/nonexistent/x.sh", false).await;
    let (s, v) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["state"], "closed");
    let events = env.wait_events(thread, 1).await;
    let results = events.iter().find(|e| e["kind"] == "results").unwrap();
    assert!(results["body"]["text"].as_str().unwrap().contains("not run"));
    let sent = env.wait_sent("nier-1", 2).await;
    assert!(sent[1].contains("Not run now: do not run it yourself."), "{sent:?}");
    let (s, _) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn dismissing_a_script_closes_it_and_tells_the_agent_not_to_run_it() {
    let env = common::env().await;
    let sdir = tempfile::tempdir().unwrap();
    let cmd = script(sdir.path(), "later.sh", "echo no");
    let (id, thread) = script_item(&env, &cmd, true).await;
    let (s, v) = env.call("POST", &format!("/api/items/{id}/dismiss"), None).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["state"], "closed");
    let events = env.wait_events(thread, 1).await;
    let results = events.iter().find(|e| e["kind"] == "results").unwrap();
    assert!(results["body"]["text"].as_str().unwrap().contains("not run"));
    let sent = env.wait_sent("nier-1", 2).await;
    let context = nier::engine::from_app(&format!("The items the person's answers refer to:\n- Item #{id} (script): \"install\". Not run now: do not run it yourself."));
    assert_eq!(sent[1..], [format!("My answers in Nier:\n- Item #{id}: Not now\n\n{context}")], "one message: the person's choice first, Nier's part after");
    assert!(!sdir.path().join("later.log").exists());
    let (s, _) = env.call("POST", &format!("/api/items/{id}/dismiss"), None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn run_script_button_is_non_blocking_unless_the_worker_says_it_cannot_continue() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.settle(thread).await;
    let worker = nier::db::workers::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    let sdir = tempfile::tempdir().unwrap();
    let cmd = script(sdir.path(), "a.sh", "true");
    let a = nier::services::buttons::press(&env.state, &worker, "run-script", "optional", Some(json!({"cmd": cmd}))).await.unwrap();
    let b = nier::services::buttons::press(&env.state, &worker, "run-script", "needed", Some(json!({"cmd": cmd, "blocking": true}))).await.unwrap();
    let (_, list) = env.call("GET", "/api/items", None).await;
    let find = |r: &serde_json::Value| list.as_array().unwrap().iter().find(|i| i["id"] == r["item_id"]).unwrap().clone();
    assert_eq!(find(&a)["blocking"], false);
    assert_eq!(find(&b)["blocking"], true);
}
