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

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

struct Started {
    env: common::Env,
    id: i64,
    thread: i64,
    dir: tempfile::TempDir,
}

fn start_then_stop_nier(body: &str) -> Started {
    let first = runtime();
    let started = first.block_on(async {
        let env = common::env().await;
        let dir = tempfile::tempdir().unwrap();
        let cmd = script(dir.path(), "long.sh", body);
        let (id, thread) = script_item(&env, &cmd, false).await;
        let (s, v) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
        assert_eq!(s, 200, "{v}");
        for _ in 0..200 {
            let log = std::fs::read_to_string(dir.path().join("long.log")).unwrap_or_default();
            if log.contains("started") && run_file(&env, "run").is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        Started { env, id, thread, dir }
    });
    drop(first);
    started
}

fn run_file(env: &common::Env, ext: &str) -> Option<std::path::PathBuf> {
    let dir = nier::services::scripts::runs_dir(&env.state);
    std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == ext))
}

async fn restarted(env: &common::Env) -> nier::AppState {
    let pool = nier::db::connect(&env.state.config.db_path).await.unwrap();
    let state = nier::AppState::new(pool, env.state.config.clone(), env.engine.clone(), env.sink.clone());
    nier::services::scripts::resume(&state).await.unwrap();
    state
}

async fn settled(state: &nier::AppState, id: i64) -> nier::services::items::ItemView {
    for _ in 0..300 {
        let found = items::list(state, None, None, true).await.unwrap().into_iter().find(|i| i.id == id && i.state == "closed");
        if let Some(item) = found {
            return item;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("item {id} never settled");
}

fn result_text(env: &common::Env, thread: i64) -> String {
    runtime().block_on(async {
        let events = env.wait_events(thread, 1).await;
        events.iter().find(|e| e["kind"] == "results").unwrap()["body"]["text"].as_str().unwrap().to_string()
    })
}

#[test]
fn a_script_still_running_over_a_restart_writes_on_and_is_settled() {
    let s = start_then_stop_nier("echo started; sleep 1.5; echo after the restart; echo and more; exit 4");
    let second = runtime();
    let done = second.block_on(async {
        let state = restarted(&s.env).await;
        settled(&state, s.id).await
    });
    let run = done.run.unwrap();
    assert_eq!((run.state.as_str(), run.exit_code), ("failed", Some(4)), "no SIGPIPE: {:?}", run.lines);
    assert_eq!(run.lines, ["started", "after the restart", "and more"]);
    assert!(result_text(&s.env, s.thread).contains("exit 4"));
    assert!(run_file(&s.env, "run").is_none() && run_file(&s.env, "end").is_none());
}

#[test]
fn a_script_that_ended_while_nier_was_down_is_settled_with_its_code() {
    let s = start_then_stop_nier("echo started; sleep 0.5; echo finished; exit 0");
    for _ in 0..200 {
        if run_file(&s.env, "end").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(run_file(&s.env, "end").is_some());
    let done = runtime().block_on(async {
        let state = restarted(&s.env).await;
        settled(&state, s.id).await
    });
    let run = done.run.unwrap();
    assert_eq!((run.state.as_str(), run.exit_code), ("done", Some(0)));
    assert_eq!(run.lines, ["started", "finished"]);
    assert!(s.dir.path().join("long.log").exists());
}

fn assert_unknown(s: &Started) {
    let done = runtime().block_on(async {
        let state = restarted(&s.env).await;
        settled(&state, s.id).await
    });
    let run = done.run.unwrap();
    assert_eq!((run.state.as_str(), run.exit_code), ("failed", None));
    assert!(result_text(&s.env, s.thread).contains("Nier restarted while it ran, so how it ended is unknown"));
}

fn kill_run(env: &common::Env) -> serde_json::Value {
    let wrapper: serde_json::Value = serde_json::from_slice(&std::fs::read(run_file(env, "run").unwrap()).unwrap()).unwrap();
    let group = format!("-{}", wrapper["pid"].as_u64().unwrap());
    assert!(std::process::Command::new("kill").args(["-KILL", "--", &group]).status().unwrap().success());
    wrapper
}

#[test]
fn a_script_that_is_gone_after_a_restart_is_settled_as_unknown() {
    let s = start_then_stop_nier("echo started; sleep 30");
    kill_run(&s.env);
    assert_unknown(&s);
}

#[test]
fn a_running_item_with_no_run_file_is_settled_as_unknown() {
    let s = start_then_stop_nier("echo started; sleep 30");
    let file = run_file(&s.env, "run").unwrap();
    kill_run(&s.env);
    std::fs::remove_file(file).unwrap();
    assert_unknown(&s);
}

#[test]
fn a_pid_reused_by_another_process_is_not_followed() {
    let s = start_then_stop_nier("echo started; sleep 30");
    let file = run_file(&s.env, "run").unwrap();
    kill_run(&s.env);
    std::fs::write(file, json!({"pid": std::process::id(), "start": 1}).to_string()).unwrap();
    assert_unknown(&s);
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
