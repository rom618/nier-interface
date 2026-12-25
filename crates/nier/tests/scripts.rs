mod common;
use nier::db::items::NewItem;
use nier::services::items;
use serde_json::json;

async fn script_item(env: &common::Env, cmd: &str, sudo: bool) -> (i64, i64) {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let topic = t["id"].as_i64().unwrap();
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let n = NewItem { kind: "script".into(), text: "install".into(), short: "install".into(), topic_id: Some(topic), thread_id: Some(thread), blocking: true, cmd: Some(cmd.into()), sudo, ..Default::default() };
    (items::create(&env.state, n).await.unwrap().id, thread)
}

fn script(dir: &std::path::Path, name: &str, body: &str) -> String {
    // This program is a test: scripts are run by the `nier.exe` built with it.
    #[cfg(windows)]
    nier::platform::shell::use_runner(std::path::Path::new(env!("CARGO_BIN_EXE_nier")));
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/bash\n{body}\n")).unwrap();
    common::make_executable(&p);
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
    assert_eq!(results["body"]["items"][0]["script_failed"], true);
    assert_eq!(results["body"]["items"][0]["sudo"], false);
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
    let (s, _) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 409);
    let closed = closed_entry(&env, id).await;
    assert_eq!(closed["can_run_again"], false);
}

async fn closed_entry(env: &common::Env, id: i64) -> serde_json::Value {
    let (_, list) = env.call("GET", "/api/items/closed", None).await;
    list.as_array().unwrap().iter().find(|i| i["id"] == id).unwrap().clone()
}

async fn item(env: &common::Env, id: i64) -> serde_json::Value {
    let (_, list) = env.call("GET", "/api/items?all=true", None).await;
    list.as_array().unwrap().iter().find(|i| i["id"] == id).unwrap().clone()
}

async fn result_texts(env: &common::Env, thread: i64, n: usize) -> Vec<String> {
    for _ in 0..300 {
        let texts: Vec<String> = env.events(thread).await.iter().filter(|e| e["kind"] == "results").map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect();
        if texts.len() >= n {
            return texts;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("fewer than {n} results");
}

async fn run_to(env: &common::Env, id: i64, want: &str) -> serde_json::Value {
    let (s, v) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["state"], "open");
    wait_run(env, id, want).await
}

#[tokio::test]
async fn a_failed_script_runs_again_and_the_agent_gets_the_new_result() {
    let env = common::env().await;
    let sdir = tempfile::tempdir().unwrap();
    let cmd = script(sdir.path(), "flaky.sh", "if [ -e ready ]; then echo ok; else echo not yet; exit 1; fi");
    let (id, thread) = script_item(&env, &cmd, false).await;
    let failed = run_to(&env, id, "failed").await;
    assert_eq!(failed["closed"]["fail"], true);
    assert_eq!(closed_entry(&env, id).await["can_run_again"], true);
    result_texts(&env, thread, 1).await;
    run_to(&env, id, "failed").await;
    result_texts(&env, thread, 2).await;
    let folder = env.topic_folder("job").await;
    std::fs::write(folder.join("ready"), "").unwrap();
    let done = run_to(&env, id, "done").await;
    assert_eq!(done["closed"]["fail"], false);
    assert_eq!(done["run"]["lines"], json!(["ok"]));
    let texts = result_texts(&env, thread, 3).await;
    assert!(!texts[0].contains("run again; "), "{texts:?}");
    assert!(texts[1].contains("run again; exit 1") && texts[2].contains("run again; exit 0"), "{texts:?}");
}

#[tokio::test]
async fn two_run_again_calls_at_once_start_one_run() {
    let env = common::env().await;
    let sdir = tempfile::tempdir().unwrap();
    let cmd = script(sdir.path(), "count.sh", "echo x >> \"$(dirname \"$0\")/runs\"; sleep 0.3; exit 1");
    let (id, _) = script_item(&env, &cmd, false).await;
    run_to(&env, id, "failed").await;
    let path = format!("/api/items/{id}/run");
    let (a, b) = tokio::join!(env.call("POST", &path, None), env.call("POST", &path, None));
    let mut codes = [a.0.as_u16(), b.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 409]);
    wait_run(&env, id, "failed").await;
    assert_eq!(std::fs::read_to_string(sdir.path().join("runs")).unwrap(), "x\nx\n");
}

#[tokio::test]
async fn running_again_a_script_whose_file_is_gone_is_refused_and_leaves_it_closed() {
    let env = common::env().await;
    let sdir = tempfile::tempdir().unwrap();
    let cmd = script(sdir.path(), "gone.sh", "exit 2");
    let (id, _) = script_item(&env, &cmd, false).await;
    run_to(&env, id, "failed").await;
    std::fs::remove_file(&cmd).unwrap();
    let (s, v) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 409);
    assert_eq!(v["error"], "the script file no longer exists; ask the agent for a new one");
    let kept = item(&env, id).await;
    assert_eq!((kept["state"].as_str(), kept["run"]["state"].as_str()), (Some("closed"), Some("failed")));
}

async fn with_fake_pkexec(dir: &std::path::Path) -> common::Env {
    let mut env = common::env_with(|c| c.polkit_agent = Some(true)).await;
    let flag = dir.join("dismiss");
    #[cfg(unix)]
    let fake = script(dir, "pkexec", &format!("if [ -e {} ]; then echo 'Error executing command as another user: Request dismissed' >&2; exit 126; fi\nexec \"$@\"", flag.display()));
    // Stands in for the administrator window, which no test can answer: 1223 is what a refusal returns.
    #[cfg(windows)]
    let fake = {
        let fake = dir.join("pkexec.cmd");
        let refused = nier::platform::shell::DISMISSED_LINE;
        std::fs::write(&fake, format!("@if exist \"{}\" (\r\necho {refused}>&2\r\nexit 1223\r\n)\r\n@\"%ProgramFiles%\\Git\\bin\\bash.exe\" \"%~1\"\r\n", flag.display())).unwrap();
        fake.to_string_lossy().into_owned()
    };
    env.state.pkexec = fake.into();
    env
}

async fn wait_until(env: &common::Env, id: i64, ready: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    for _ in 0..300 {
        let found = item(env, id).await;
        if ready(&found) {
            return found;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("item {id} never got there: {}", item(env, id).await);
}

#[tokio::test]
async fn a_closed_password_window_leaves_a_first_run_as_not_run() {
    let sdir = tempfile::tempdir().unwrap();
    let env = with_fake_pkexec(sdir.path()).await;
    std::fs::write(sdir.path().join("dismiss"), "").unwrap();
    let cmd = script(sdir.path(), "root.sh", "echo as root");
    let (id, thread) = script_item(&env, &cmd, true).await;
    let (s, _) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 200);
    let back = wait_until(&env, id, |i| !i["run_note"].is_null()).await;
    assert_eq!(back["state"], "open");
    assert!(back["run"].is_null());
    assert_eq!(back["run_note"], if cfg!(windows) { "The administrator window was refused, so nothing ran." } else { "The password window was closed, so nothing ran." });
    assert!(env.events(thread).await.iter().all(|e| e["kind"] != "results"), "nothing is delivered");
    std::fs::remove_file(sdir.path().join("dismiss")).unwrap();
    let done = run_to(&env, id, "done").await;
    assert!(done["run_note"].is_null());
    assert_eq!(done["run"]["lines"], json!(["as root"]));
}

#[tokio::test]
async fn a_cancelled_first_run_can_still_be_dismissed() {
    let sdir = tempfile::tempdir().unwrap();
    let env = with_fake_pkexec(sdir.path()).await;
    std::fs::write(sdir.path().join("dismiss"), "").unwrap();
    let cmd = script(sdir.path(), "root.sh", "true");
    let (id, _) = script_item(&env, &cmd, true).await;
    env.call("POST", &format!("/api/items/{id}/run"), None).await;
    wait_until(&env, id, |i| !i["run_note"].is_null()).await;
    let (s, v) = env.call("POST", &format!("/api/items/{id}/dismiss"), None).await;
    assert_eq!(s, 200, "{v}");
}

#[tokio::test]
async fn a_closed_password_window_on_a_run_again_puts_the_failure_back() {
    let sdir = tempfile::tempdir().unwrap();
    let env = with_fake_pkexec(sdir.path()).await;
    let cmd = script(sdir.path(), "root.sh", "echo broke; exit 5");
    let (id, thread) = script_item(&env, &cmd, true).await;
    let failed = run_to(&env, id, "failed").await;
    result_texts(&env, thread, 1).await;
    let line = failed["closed"]["line"].clone();
    std::fs::write(sdir.path().join("dismiss"), "").unwrap();
    let (s, _) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
    assert_eq!(s, 200);
    let back = wait_until(&env, id, |i| i["state"] == "closed").await;
    assert_eq!(back["closed"]["line"], line);
    assert_eq!(back["closed"]["fail"], true);
    assert_eq!(back["run"]["state"], "failed");
    assert_eq!(back["run"]["exit_code"], 5);
    assert_eq!(back["run"]["lines"], json!(["broke"]));
    assert!(back["run_note"].is_null());
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(result_texts(&env, thread, 1).await.len(), 1);
}

#[tokio::test]
async fn a_script_that_exits_126_itself_is_a_normal_failure() {
    let sdir = tempfile::tempdir().unwrap();
    let env = with_fake_pkexec(sdir.path()).await;
    let cmd = script(sdir.path(), "root.sh", "echo not allowed; exit 126");
    let (id, thread) = script_item(&env, &cmd, true).await;
    let failed = run_to(&env, id, "failed").await;
    assert_eq!(failed["run"]["exit_code"], 126);
    assert!(result_texts(&env, thread, 1).await[0].contains("exit 126"));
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
    let pid = wrapper["pid"].as_u64().unwrap();
    #[cfg(unix)]
    assert!(std::process::Command::new("kill").args(["-KILL", "--", &format!("-{pid}")]).status().unwrap().success());
    #[cfg(windows)]
    assert!(std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).status().unwrap().success());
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
    let gone = if cfg!(windows) { r"C:\nonexistent\x.sh" } else { "/nonexistent/x.sh" };
    let (id, thread) = script_item(&env, gone, false).await;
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
    let (s, _) = env.call("POST", &format!("/api/items/{id}/run"), None).await;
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
