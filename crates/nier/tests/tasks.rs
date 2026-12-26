mod common;
use nier::engine::claude_code::transcript::Parser;
use nier::engine::{EngineEventKind, fake::FakeEngine};
use serde_json::json;

fn fixture_kinds() -> Vec<EngineEventKind> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tasks.jsonl");
    let mut parser = Parser::new();
    std::fs::read_to_string(path).unwrap().lines().flat_map(|l| parser.parse_line(l)).map(|e| e.kind).filter(|k| !matches!(k, EngineEventKind::UserText { .. })).collect()
}

fn feed(engine: &FakeEngine, name: &str, kinds: Vec<EngineEventKind>) {
    for k in kinds {
        engine.push(name, k);
    }
}

async fn tasks(env: &common::Env, t: i64) -> Vec<(String, String)> {
    let (s, v) = env.call("GET", &format!("/api/threads/{t}/tasks"), None).await;
    assert_eq!(s, 200);
    v.as_array().unwrap().iter().map(|x| (x["text"].as_str().unwrap().to_string(), x["state"].as_str().unwrap().to_string())).collect()
}

async fn wait_tasks(env: &common::Env, t: i64, states: &[&str]) -> Vec<(String, String)> {
    for _ in 0..200 {
        let list = tasks(env, t).await;
        if list.iter().map(|(_, s)| s.as_str()).eq(states.iter().copied()) {
            return list;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("never got tasks in states {states:?}: {:?}", tasks(env, t).await);
}

#[tokio::test]
async fn real_transcript_fixture_gives_the_checklist() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let before = env.events(t).await.len();
    let kinds = fixture_kinds();
    let calls = kinds.iter().filter(|k| matches!(k, EngineEventKind::ToolCall { .. } | EngineEventKind::ToolResult { .. })).count();
    feed(&env.engine, "nier-1", kinds);
    env.wait_events(t, before + calls).await;
    let list = wait_tasks(&env, t, &["done", "todo", "todo"]).await;
    assert_eq!(list[0].0, "Step 1: Confirm task tools are loaded");
}

fn tool_pair(id: &str, name: &str, input: serde_json::Value, result: &str) -> Vec<EngineEventKind> {
    vec![EngineEventKind::ToolCall { id: id.into(), name: name.into(), input }, EngineEventKind::ToolResult { tool_use_id: id.into(), content: result.into(), is_error: false }]
}

async fn task_rows(env: &common::Env, t: i64) -> Vec<(String, String, String)> {
    let (_, v) = env.call("GET", &format!("/api/threads/{t}/tasks"), None).await;
    v.as_array().unwrap().iter().map(|x| (x["id"].as_str().unwrap().to_string(), x["text"].as_str().unwrap().to_string(), x["state"].as_str().unwrap().to_string())).collect()
}

async fn item_state(env: &common::Env, id: i64) -> String {
    sqlx::query_scalar("SELECT state FROM items WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap()
}

async fn forget_tasks(env: &common::Env) {
    for sql in ["DELETE FROM items", "DELETE FROM sqlite_sequence WHERE name = 'items'", "DELETE FROM thread_task_items", "DELETE FROM thread_task_links", "DELETE FROM thread_task_steps"] {
        sqlx::query(sql).execute(&env.state.pool).await.unwrap();
    }
}

async fn kept(env: &common::Env, t: i64, text: &str, run: bool) {
    let topic_id = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap().topic_id;
    let task = nier::db::tasks::TaskInsert { topic_id, thread_id: Some(t), text, short: text, run, progress: None, note: None, not_before: None, after: &[], event_id: None, origin: "task" };
    nier::db::tasks::insert(&env.state.pool, &task, 1).await.unwrap();
}

async fn started(env: &common::Env, t: i64) {
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
}

async fn wait_rows(env: &common::Env, t: i64, want: Vec<(&str, &str, &str)>) {
    let want: Vec<(String, String, String)> = want.into_iter().map(|(a, b, c)| (a.into(), b.into(), c.into())).collect();
    for _ in 0..200 {
        if task_rows(env, t).await == want {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(task_rows(env, t).await, want);
}

#[tokio::test]
async fn uc_tasks_6_the_list_survives_a_new_session() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", tool_pair("c1", "TaskCreate", json!({"subject": "a"}), "Task #1 created successfully: a"));
    feed(&env.engine, "nier-1", tool_pair("c2", "TaskCreate", json!({"subject": "b"}), "Task #2 created successfully: b"));
    wait_rows(&env, t, vec![("1", "a", "todo"), ("2", "b", "todo")]).await;
    env.engine.die("nier-1");
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "again"}))).await;
    env.wait_sent("nier-2", 2).await;
    assert_eq!(task_rows(&env, t).await, vec![("1".into(), "a".into(), "todo".into()), ("2".into(), "b".into(), "todo".into())]);
}

#[tokio::test]
async fn uc_tasks_6_an_engine_switch_keeps_the_list() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", tool_pair("c1", "TaskCreate", json!({"subject": "a"}), "Task #1 created successfully: a"));
    wait_rows(&env, t, vec![("1", "a", "todo")]).await;
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.settle(t).await;
    let mut status = axum::http::StatusCode::CONFLICT;
    for _ in 0..200 {
        status = env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await.0;
        if status == 200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(status, 200);
    assert_eq!(task_rows(&env, t).await, vec![("1".into(), "a".into(), "todo".into())]);
}

#[tokio::test]
async fn uc_tasks_7_a_deleted_task_is_hidden_and_kept() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", tool_pair("c1", "TaskCreate", json!({"subject": "a"}), "Task #1 created successfully: a"));
    feed(&env.engine, "nier-1", tool_pair("c2", "TaskCreate", json!({"subject": "b"}), "Task #2 created successfully: b"));
    feed(&env.engine, "nier-1", tool_pair("u1", "TaskUpdate", json!({"taskId": "1", "status": "deleted"}), "Updated task #1 status"));
    wait_rows(&env, t, vec![("2", "b", "todo")]).await;
    assert_eq!(item_state(&env, 1).await, "dismissed");
}

#[tokio::test]
async fn a_replayed_tool_result_applies_once() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", tool_pair("c1", "TaskCreate", json!({"subject": "a"}), "Task #1 created successfully: a"));
    wait_rows(&env, t, vec![("1", "a", "todo")]).await;
    nier::services::task_ingest::on_result(&env.state, t, Some("s".into()), "c1").await;
    nier::services::task_ingest::on_result(&env.state, t, Some("s".into()), "c1").await;
    assert_eq!(task_rows(&env, t).await.len(), 1);
}

#[tokio::test]
async fn backfill_imports_the_session_once_and_later_updates_map_through_the_link() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", fixture_kinds());
    wait_rows(&env, t, vec![("1", "Step 1: Confirm task tools are loaded", "done"), ("2", "Step 2: Record the task list state", "todo"), ("3", "Step 3: Report the result to the user", "todo")]).await;
    let before = task_rows(&env, t).await;
    forget_tasks(&env).await;
    nier::services::task_ingest::backfill(&env.state).await.unwrap();
    nier::services::task_ingest::backfill(&env.state).await.unwrap();
    assert_eq!(task_rows(&env, t).await, before);
    feed(&env.engine, "nier-1", tool_pair("u9", "TaskUpdate", json!({"taskId": "2", "status": "completed"}), "Updated task #2 status"));
    for _ in 0..200 {
        if task_rows(&env, t).await[1].2 == "done" {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the update never mapped through the link");
}

#[tokio::test]
async fn unknown_thread_is_404() {
    let env = common::env().await;
    let (s, _) = env.call("GET", "/api/threads/999/tasks", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_finished_task_tool_call_is_published_on_the_stream() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let mut rx = env.state.bus.subscribe();
    feed(&env.engine, "nier-1", fixture_kinds());
    let mut last = None;
    for _ in 0..200 {
        match tokio::time::timeout(std::time::Duration::from_millis(50), rx.recv()).await {
            Ok(Ok(nier::services::stream::StreamMsg::Tasks { thread_id, tasks })) if thread_id == t => last = Some(tasks),
            Ok(_) => {}
            Err(_) => {
                if last.as_ref().is_some_and(|l| l.len() == 3) {
                    break;
                }
            }
        }
    }
    assert_eq!(last.unwrap().len(), 3);
}

#[tokio::test]
async fn a_resumed_worker_keeps_the_tasks_of_its_session() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    feed(&env.engine, "nier-1", fixture_kinds());
    wait_tasks(&env, t, &["done", "todo", "todo"]).await;
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.settle(t).await;
    let mut answer = (axum::http::StatusCode::CONFLICT, json!(null));
    for _ in 0..200 {
        answer = env.call("POST", &format!("/api/threads/{t}/mode"), Some(json!({"mode": "plan"}))).await;
        if answer.0 == 200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(answer.0, 200, "the worker never went idle: {}", answer.1);
    for _ in 0..200 {
        if env.engine.spec("nier-2").is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(env.engine.spec("nier-2").unwrap().resume.is_some());
    let mut sessions = Vec::new();
    for _ in 0..200 {
        sessions = nier::db::workers::sessions_for_thread(&env.state.pool, t).await.unwrap();
        if sessions.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(sessions.len() == 2 && sessions[0] == sessions[1], "the restart resumed the same session: {sessions:?}");
    assert_eq!(tasks(&env, t).await.len(), 3);
}

#[tokio::test]
async fn a_create_with_nier_task_links_to_the_kept_task_without_a_duplicate() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", tool_pair("c1", "TaskCreate", json!({"subject": "a"}), "Task #1 created successfully: a"));
    wait_rows(&env, t, vec![("1", "a", "todo")]).await;
    env.engine.die("nier-1");
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "again"}))).await;
    env.wait_sent("nier-2", 2).await;
    feed(&env.engine, "nier-2", tool_pair("c2", "TaskCreate", json!({"subject": "a reworded", "metadata": {"nier_task": 1}}), "Task #1 created successfully: a reworded"));
    feed(&env.engine, "nier-2", tool_pair("u2", "TaskUpdate", json!({"taskId": "1", "status": "completed"}), "Updated task #1 status"));
    wait_rows(&env, t, vec![("1", "a", "done")]).await;
}

fn agy_calls() -> Vec<serde_json::Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy-update-steps.jsonl");
    std::fs::read_to_string(path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn steps_pair(id: &str, steps: serde_json::Value) -> Vec<EngineEventKind> {
    tool_pair(id, "update_steps", json!({"steps": steps}), "")
}

#[tokio::test]
async fn agy_steps_of_thread_99_give_six_tasks() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed_agy_calls(&env, t).await;
}

async fn feed_agy_calls(env: &common::Env, t: i64) -> Vec<(String, String, String)> {
    let calls = agy_calls();
    let last = calls[3]["input"]["steps"].as_array().unwrap().clone();
    for c in &calls {
        feed(&env.engine, "nier-1", tool_pair(c["id"].as_str().unwrap(), "update_steps", c["input"].clone(), ""));
    }
    let states = ["run", "run", "done", "run", "run", "run"];
    let want: Vec<(String, String, String)> = last.iter().zip(states).enumerate().map(|(i, (s, st))| ((i + 1).to_string(), s["title"].as_str().unwrap().to_string(), st.to_string())).collect();
    for _ in 0..200 {
        if task_rows(env, t).await == want {
            return want;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(task_rows(env, t).await, want);
    want
}

#[tokio::test]
async fn a_dropped_open_step_is_removed_and_a_done_one_kept() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", steps_pair("s1", json!([{"title": "a", "status": "in_progress"}, {"title": "b", "status": "done"}, {"title": "c", "status": "pending"}])));
    wait_rows(&env, t, vec![("1", "a", "run"), ("2", "b", "done"), ("3", "c", "todo")]).await;
    feed(&env.engine, "nier-1", steps_pair("s2", json!([{"title": "a", "status": "in_progress"}])));
    wait_rows(&env, t, vec![("1", "a", "run"), ("2", "b", "done")]).await;
    assert_eq!(item_state(&env, 3).await, "dismissed");
}

#[tokio::test]
async fn a_new_session_adopts_open_tasks_by_title() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", steps_pair("s1", json!([{"title": "a", "status": "pending"}, {"title": "b", "status": "pending"}])));
    wait_rows(&env, t, vec![("1", "a", "todo"), ("2", "b", "todo")]).await;
    env.engine.die("nier-1");
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "again"}))).await;
    env.wait_sent("nier-2", 2).await;
    feed(&env.engine, "nier-2", steps_pair("s2", json!([{"title": "a", "status": "in_progress"}, {"title": "b", "status": "pending"}, {"title": "c", "status": "pending"}])));
    wait_rows(&env, t, vec![("1", "a", "run"), ("2", "b", "todo"), ("3", "c", "todo")]).await;
}

#[tokio::test]
async fn backfill_imports_agy_steps_once_even_after_an_old_marker() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    let before = feed_agy_calls(&env, t).await;
    forget_tasks(&env).await;
    nier::db::tasks::mark_step(&env.state.pool, &format!("backfill:{t}"), t, 1).await.unwrap();
    sqlx::query("UPDATE threads SET engine = 'agy' WHERE id = ?").bind(t).execute(&env.state.pool).await.unwrap();
    nier::services::task_ingest::backfill(&env.state).await.unwrap();
    assert_eq!(task_rows(&env, t).await, before);
    nier::services::task_ingest::backfill(&env.state).await.unwrap();
    assert_eq!(task_rows(&env, t).await, before);
}

#[tokio::test]
async fn an_agy_bootstrap_with_open_tasks_asks_for_update_steps() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", steps_pair("s1", json!([{"title": "a", "status": "in_progress"}, {"title": "b", "status": "pending"}])));
    wait_rows(&env, t, vec![("1", "a", "run"), ("2", "b", "todo")]).await;
    let thread = nier::db::topics::get_thread(&env.state.pool, t).await.unwrap().unwrap();
    let topic = nier::db::topics::get_topic(&env.state.pool, thread.topic_id).await.unwrap().unwrap();
    let block = nier::services::topics::topic_block(&env.state, &topic, t, "agy").await.unwrap();
    assert_eq!(block.tasks, nier::services::bootstrap::TaskTool::Steps);
    let text = nier::services::bootstrap::build(&block, &nier::services::bootstrap::HandoffState::Missing, &[], false);
    assert!(text.contains("update_steps") && text.contains("- #1 [in progress] \"a\"") && text.contains("call update_steps once"));
    assert!(!text.contains("TaskCreate") && !text.contains("task-add"));
}

async fn snapshot_rows(env: &common::Env) -> (Vec<(i64, String, i64)>, Vec<(i64, String)>) {
    let links = sqlx::query_as("SELECT rowid, local_id, num FROM thread_task_links ORDER BY rowid").fetch_all(&env.state.pool).await.unwrap();
    let tasks = sqlx::query_as("SELECT updated, text FROM items ORDER BY id").fetch_all(&env.state.pool).await.unwrap();
    (links, tasks)
}

async fn after_thread_marker(env: &common::Env, t: i64, id: &str) {
    for _ in 0..200 {
        if nier::db::tasks::has_steps(&env.state.pool, t).await.unwrap() && sqlx::query_scalar::<_, i64>("SELECT count(*) FROM thread_task_steps WHERE tool_use_id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap() == 1 {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("{id} not applied");
}

#[tokio::test]
async fn a_step_snapshot_that_returns_the_exact_title_adopts_the_task_without_a_duplicate() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    kept(&env, t, "a", true).await;
    feed(&env.engine, "nier-1", steps_pair("s1", json!([{"title": "a", "status": "in_progress"}])));
    after_thread_marker(&env, t, "s1").await;
    wait_rows(&env, t, vec![("1", "a", "run")]).await;
}

#[tokio::test]
async fn a_position_never_takes_a_done_task() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", steps_pair("s1", json!([{"title": "A", "status": "done"}, {"title": "B", "status": "pending"}, {"title": "C", "status": "pending"}])));
    wait_rows(&env, t, vec![("1", "A", "done"), ("2", "B", "todo"), ("3", "C", "todo")]).await;
    feed(&env.engine, "nier-1", steps_pair("s2", json!([{"title": "B2", "status": "pending"}, {"title": "C2", "status": "pending"}])));
    wait_rows(&env, t, vec![("1", "A", "done"), ("4", "B2", "todo"), ("5", "C2", "todo")]).await;
}

#[tokio::test]
async fn a_position_applies_only_when_the_count_is_unchanged() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", steps_pair("s1", json!([{"title": "A", "status": "pending"}, {"title": "B", "status": "pending"}, {"title": "C", "status": "pending"}])));
    wait_rows(&env, t, vec![("1", "A", "todo"), ("2", "B", "todo"), ("3", "C", "todo")]).await;
    feed(&env.engine, "nier-1", steps_pair("s2", json!([{"title": "X", "status": "pending"}, {"title": "A2", "status": "pending"}, {"title": "B", "status": "pending"}, {"title": "C", "status": "pending"}])));
    wait_rows(&env, t, vec![("2", "B", "todo"), ("3", "C", "todo"), ("4", "X", "todo"), ("5", "A2", "todo")]).await;
}

#[tokio::test]
async fn an_empty_step_list_changes_nothing() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    feed(&env.engine, "nier-1", steps_pair("s1", json!([{"title": "a", "status": "pending"}, {"title": "b", "status": "done"}])));
    wait_rows(&env, t, vec![("1", "a", "todo"), ("2", "b", "done")]).await;
    feed(&env.engine, "nier-1", steps_pair("s2", json!([])));
    after_thread_marker(&env, t, "s2").await;
    wait_rows(&env, t, vec![("1", "a", "todo"), ("2", "b", "done")]).await;
}

#[tokio::test]
async fn an_identical_step_snapshot_writes_nothing() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    let steps = json!([{"title": "a", "status": "in_progress"}, {"title": "b", "status": "pending"}]);
    feed(&env.engine, "nier-1", steps_pair("s1", steps.clone()));
    wait_rows(&env, t, vec![("1", "a", "run"), ("2", "b", "todo")]).await;
    after_thread_marker(&env, t, "s1").await;
    let before = snapshot_rows(&env).await;
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    feed(&env.engine, "nier-1", steps_pair("s2", steps));
    after_thread_marker(&env, t, "s2").await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(snapshot_rows(&env).await, before);
}

#[tokio::test]
async fn one_snapshot_never_adopts_the_same_open_task_twice() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    started(&env, t).await;
    kept(&env, t, "a", false).await;
    kept(&env, t, "a", false).await;
    feed(&env.engine, "nier-1", steps_pair("s1", json!([{"title": "a", "status": "in_progress"}, {"title": "a", "status": "pending"}])));
    wait_rows(&env, t, vec![("1", "a", "run"), ("2", "a", "todo")]).await;
}
