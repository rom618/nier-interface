mod common;
use nier::engine::{Engine, EngineEventKind};
use nier::services::bugs::BugKind;
use nier::services::{bootstrap, workers};
use serde_json::json;

async fn say(env: &common::Env, thread: i64, text: &str) {
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": text}))).await;
    assert_eq!(s, 200);
    env.settle(thread).await;
}

fn kinds(events: &[serde_json::Value]) -> Vec<String> {
    events.iter().map(|e| format!("{}:{}", e["kind"].as_str().unwrap(), e["body"]["text"].as_str().unwrap_or(""))).collect()
}

#[tokio::test]
async fn message_starts_worker_once_and_conversation_hides_bootstrap() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hello").await;
    let events = env.wait_events(t, 2).await;
    assert_eq!(kinds(&events), vec!["user_text:hello", "assistant_text:echo: hello"]);
    say(&env, t, "again").await;
    let events = env.wait_events(t, 4).await;
    assert_eq!(kinds(&events)[2..], ["user_text:again", "assistant_text:echo: again"]);
    assert_eq!(env.engine.names().len(), 1);
    let sent = env.engine.sent("nier-1");
    assert!(sent[0].starts_with(nier::engine::APP_LABEL) && nier::engine::is_internal(&sent[0]));
    assert_eq!(&sent[1..], ["hello", "again"]);
    let (_, health) = env.call("GET", "/api/health", None).await;
    assert_eq!(health["workers"], 1);
}

#[tokio::test]
async fn message_errors() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (s, _) = env.call("POST", "/api/threads/999/messages", Some(json!({"text": "x"}))).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "  "}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "x".repeat(100_001)}))).await;
    assert_eq!(s, 400);
    env.call("POST", &format!("/api/threads/{t}/pause"), None).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "x"}))).await;
    assert_eq!(s, 409);
    env.call("POST", &format!("/api/threads/{t}/done"), None).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "x"}))).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn idle_swap_leaves_a_marker_and_next_worker_gets_handoff_and_tail() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "first question").await;
    env.wait_events(t, 2).await;
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await;
    assert_eq!(report.swapped, 1);
    assert_eq!(env.state.workers.len(), 0);
    let folder = env.topic_folder("job").await;
    let handoff = bootstrap::latest_handoff(&folder, t, None).expect("handoff file");
    assert!(bootstrap::thread_handoff_dir(&folder, t).is_dir(), "the handoff is written in the thread's own dir");
    assert!(handoff.text.contains("fake conversation state"));
    say(&env, t, "second question").await;
    let events = env.wait_events(t, 5).await;
    assert_eq!(kinds(&events), vec!["user_text:first question", "assistant_text:echo: first question", "marker:Restarted from a summary", "user_text:second question", "assistant_text:echo: second question"]);
    assert_eq!(events[2]["body"], json!({"kind": "swap", "text": "Restarted from a summary", "session_id": "session-nier-1", "context_tokens": 15, "engine": "claude-code"}));
    let boot = &env.engine.sent("nier-2")[0];
    assert!(boot.contains("fake conversation state") && boot.contains("first question") && boot.contains("echo: first question"));
    assert!(env.sink.kinds().is_empty(), "{:?}", env.sink.kinds());
}

#[tokio::test]
async fn a_worker_found_again_after_a_restart_is_swapped_by_its_own_context() {
    let env = common::env_with(|c| c.idle_swap_secs = 3300).await;
    let t = env.new_thread("job").await;
    say(&env, t, "first question").await;
    env.wait_events(t, 2).await;
    env.engine.set_context("nier-1", "claude-opus-5-5", 120_000);
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    let soon = nier::db::now_ms() + 4000 * 1000;
    assert_eq!(workers::sweep_once(&fresh, soon).await.swapped, 0);
    assert_eq!(workers::sweep_once(&fresh, soon + 4000 * 1000).await.swapped, 1);
    let marker = env.events(t).await.into_iter().find(|e| e["kind"] == "marker").unwrap();
    assert_eq!(marker["body"]["context_tokens"], 120_000);
}

#[tokio::test]
async fn swap_waits_for_open_tool_call_and_pending() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "go").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "sleep 1"}) });
    env.wait_events(t, 3).await;
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await;
    assert_eq!(report.swapped, 0);
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/pause"), None).await;
    assert_eq!(s, 409);
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "done".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::AssistantText { text: "finished".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.wait_events(t, 5).await;
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'permission', '{}', 1)").bind(t).execute(&env.state.pool).await.unwrap();
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 0);
    sqlx::query("UPDATE pending SET answered = 2").execute(&env.state.pool).await.unwrap();
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
}

#[tokio::test]
async fn swap_without_handoff_reports_bug_and_restarts_from_the_record() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.set_no_handoff(true);
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    assert_eq!(env.sink.count_of(BugKind::BootstrapNoHandoff), 1);
    assert!(kinds(&env.events(t).await).contains(&"marker:Restarted from the record (the previous agent wrote no summary)".to_string()));
    assert!(env.state.workers.get(t).is_none());
    assert!(!env.engine.live_names().await.contains(&"nier-1".to_string()));
    say(&env, t, "next").await;
    let events = env.wait_events(t, 5).await;
    assert!(kinds(&events).contains(&"assistant_text:echo: next".to_string()), "{:?}", kinds(&events));
    assert!(env.engine.spec("nier-2").unwrap().bootstrap.unwrap().contains("## Where the conversation stands\nnothing recorded"));
    assert_eq!(env.engine.sent("nier-2").iter().filter(|m| !m.contains("[nier-internal]") && m.contains("next")).count(), 1);
}

#[tokio::test]
async fn an_idle_swap_the_model_never_answers_keeps_the_worker_and_is_tried_again() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.idle(t).await;
    env.engine.set_silent(true);
    env.engine.set_hold_turn_end(true);
    env.engine.set_no_handoff(true);
    env.engine.set_handoff_delay_ms(300);
    let sweep = async || workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped;
    assert_eq!(sweep().await, 0);
    assert_eq!(env.sink.count_of(BugKind::BootstrapNoHandoff), 0);
    assert!(env.state.workers.get(t).is_some());
    assert!(!kinds(&env.events(t).await).iter().any(|k| k.starts_with("marker:Restarted")));
    let asked = || env.engine.sent("nier-1").iter().filter(|m| m.contains("[nier-internal] handoff")).count();
    assert_eq!(asked(), 1);
    assert_eq!(sweep().await, 0);
    assert_eq!(asked(), 1, "the open request is not repeated");
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.idle(t).await;
    env.engine.set_silent(false);
    env.engine.set_hold_turn_end(false);
    env.engine.set_no_handoff(false);
    assert_eq!(sweep().await, 1);
    assert!(kinds(&env.events(t).await).contains(&"marker:Restarted from a summary".to_string()));
}

#[tokio::test]
async fn pausing_a_thread_whose_agent_writes_no_summary_stops_its_worker() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.idle(t).await;
    env.engine.set_no_handoff(true);
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/pause"), None).await;
    assert_eq!(s.as_u16(), 200);
    common::wait_for("the worker is stopped", async || env.state.workers.get(t).is_none()).await;
    assert!(!env.engine.live_names().await.contains(&"nier-1".to_string()));
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/archive"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s.as_u16(), 200, "{v}");
}

#[tokio::test]
async fn a_turn_that_ends_without_the_handoff_ends_the_wait() {
    let env = common::env_with(|c| c.handoff_grace_ms = 50).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.idle(t).await;
    env.engine.set_no_handoff(true);
    env.engine.set_handoff_delay_ms(60_000);
    let (s, v) = tokio::time::timeout(std::time::Duration::from_secs(10), env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"})))).await.unwrap();
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("now")), "{v}");
    assert_eq!(env.sink.count_of(BugKind::BootstrapNoHandoff), 1);
    assert!(env.state.workers.get(t).is_none());
}

#[tokio::test]
async fn a_turn_that_never_ends_leaves_the_wait_to_the_engine() {
    let env = common::env_with(|c| c.handoff_grace_ms = 50).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.idle(t).await;
    env.engine.set_hold_turn_end(true);
    env.engine.set_handoff_delay_ms(1500);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("now")), "{v}");
    assert_eq!(env.sink.count_of(BugKind::BootstrapNoHandoff), 0);
    let folder = env.topic_folder("job").await;
    assert!(bootstrap::latest_handoff(&folder, t, None).is_some());
}

#[tokio::test]
async fn died_worker_is_reported_and_next_message_starts_a_fresh_one() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.die("nier-1");
    let report = workers::sweep_once(&env.state, nier::db::now_ms()).await;
    assert_eq!(report.died, 1);
    assert_eq!(env.sink.count_of(BugKind::WorkerDied), 1);
    let report = env.sink.reports.lock().unwrap().iter().find(|r| r.kind == BugKind::WorkerDied).cloned().unwrap();
    let field = |k: &str| report.context.fields.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    assert_eq!((field("thread_id"), field("tmux")), (Some(t.to_string()), Some("nier-1".to_string())));
    assert!(field("cause").unwrap().contains("liveness check"));
    assert!(field("topic").unwrap().starts_with("job (id "));
    assert_eq!(field("last_event").as_deref(), Some("assistant_text"));
    assert_eq!(field("worker_state").as_deref(), Some("warm"));
    assert!(report.message.contains(&format!("thread_id: {t}")));
    say(&env, t, "again").await;
    let events = env.wait_events(t, 4).await;
    assert_eq!(kinds(&events)[3], "assistant_text:echo: again");
    assert!(env.engine.names().contains(&"nier-2".to_string()));
}

#[tokio::test]
async fn died_worker_found_at_send_time_is_reported_too() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.die("nier-1");
    say(&env, t, "again").await;
    env.wait_events(t, 4).await;
    assert_eq!(env.sink.count_of(BugKind::WorkerDied), 1);
}

#[tokio::test]
async fn orphan_session_is_killed_and_reported() {
    use nier::engine::{Engine, WorkerSpec};
    let env = common::env().await;
    let spec = WorkerSpec { effort: None, name: "nier-99".into(), cwd: env.dir.path().into(), model: "m".into(), perm_mode: "auto".into(), env: vec![], settings_dir: env.dir.path().join("w"), bootstrap: None, extra_dirs: vec![], allow_rules: vec![], resume: None, ephemeral: false };
    env.engine.start(spec).await.unwrap();
    let report = workers::sweep_once(&env.state, nier::db::now_ms()).await;
    assert_eq!(report.orphans, 1);
    assert_eq!(env.sink.count_of(BugKind::WorkerOrphan), 1);
    assert!(env.engine.live_names().await.is_empty());
}

#[tokio::test]
async fn undelivered_and_stuck_are_reported() {
    let env = common::env_with(|c| {
        c.undelivered_secs = 0;
        c.stuck_secs = 0;
    })
    .await;
    let t = env.new_thread("job").await;
    say(&env, t, "boot").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    say(&env, t, "no reply to this").await;
    env.wait_echoed(t, "no reply to this").await;
    sqlx::query("UPDATE events SET source_uuid = NULL WHERE json_extract(body_json, '$.text') = 'no reply to this'").execute(&env.state.pool).await.unwrap();
    env.engine.set_no_echo(true);
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 5000).await;
    assert_eq!((report.stuck, report.repaired, report.undelivered), (1, 1, 0));
    assert_eq!(env.sink.count_of(BugKind::WorkerStuck), 1);
    assert_eq!(env.sink.count_of(BugKind::MessageNotDelivered), 0);
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 6000).await;
    assert_eq!(report.undelivered, 1);
    assert_eq!(env.sink.count_of(BugKind::MessageNotDelivered), 1);
}

#[tokio::test]
async fn a_message_pasted_during_a_running_tool_is_not_reported_until_the_tool_ends() {
    let env = common::env_with(|c| {
        c.undelivered_secs = 0;
        c.stuck_secs = 3600;
    })
    .await;
    let t = env.new_thread("job").await;
    say(&env, t, "boot").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    say(&env, t, "pasted while a tool runs").await;
    env.wait_echoed(t, "pasted while a tool runs").await;
    sqlx::query("UPDATE events SET source_uuid = NULL WHERE json_extract(body_json, '$.text') = 'pasted while a tool runs'").execute(&env.state.pool).await.unwrap();
    env.engine.set_no_echo(true);
    let running = env.state.workers.get(t).unwrap();
    running.status_for_tests().open_tools.insert("tool-1".into());
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 5000).await.undelivered, 0);
    {
        let mut s = running.status_for_tests();
        s.open_tools.clear();
        s.tools_idle_since = nier::db::now_ms() + 5000;
    }
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 5000).await.undelivered, 0);
    running.status_for_tests().working = false;
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 6000).await.repaired, 1);
}

#[tokio::test]
async fn a_message_pasted_while_the_model_writes_text_is_not_reported_until_the_turn_ends_or_is_stuck() {
    let env = common::env_with(|c| {
        c.undelivered_secs = 0;
        c.stuck_secs = 3600;
    })
    .await;
    let t = env.new_thread("job").await;
    say(&env, t, "boot").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    say(&env, t, "pasted mid turn").await;
    env.wait_echoed(t, "pasted mid turn").await;
    sqlx::query("UPDATE events SET source_uuid = NULL WHERE json_extract(body_json, '$.text') = 'pasted mid turn'").execute(&env.state.pool).await.unwrap();
    env.engine.set_no_echo(true);
    let running = env.state.workers.get(t).unwrap();
    {
        let mut s = running.status_for_tests();
        s.working = true;
        s.stuck_reported = false;
        s.tools_idle_since = 0;
    }
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 41_000).await.repaired, 0);
    running.status_for_tests().stuck_reported = true;
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 42_000).await.repaired, 1);
    {
        let mut s = running.status_for_tests();
        s.stuck_reported = false;
        s.working = false;
    }
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 43_000).await.undelivered, 1);
}

#[tokio::test]
async fn an_enter_lost_after_the_agent_went_idle_is_a_candidate_without_waiting_for_stuck() {
    let env = common::env_with(|c| {
        c.undelivered_secs = 0;
        c.stuck_secs = 3600;
    })
    .await;
    let t = env.new_thread("job").await;
    say(&env, t, "boot").await;
    env.wait_events(t, 2).await;
    env.engine.set_no_echo(true);
    say(&env, t, "typed but never entered").await;
    assert!(env.state.workers.get(t).unwrap().read(|s| s.working && !s.stuck_reported && !s.turn_open_in_transcript()));
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 5000).await.repaired, 1);
}

#[tokio::test]
async fn a_worker_waiting_for_the_user_is_not_stuck() {
    let env = common::env_with(|c| {
        c.stuck_secs = 0;
    })
    .await;
    let t = env.new_thread("job").await;
    say(&env, t, "boot").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    say(&env, t, "work on it").await;
    env.wait_echoed(t, "work on it").await;
    let pid = nier::services::pending::open(&env.state, t, None, "permission", &serde_json::json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).await.unwrap();
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 5000).await;
    assert_eq!(report.stuck, 0);
    assert_eq!(env.sink.count_of(BugKind::WorkerStuck), 0);
    sqlx::query("UPDATE pending SET answered = 1 WHERE id = ?").bind(pid).execute(&env.state.pool).await.unwrap();
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 6000).await;
    assert_eq!(report.stuck, 1);
}

#[tokio::test]
async fn startup_rebuild_reattaches_live_worker_and_marks_gone_ones_dead() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    let t2 = env.new_thread("other").await;
    say(&env, t2, "hello").await;
    env.wait_events(t2, 2).await;
    env.engine.die("nier-2");
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    assert_eq!(fresh.workers.len(), 1);
    assert!(fresh.workers.get(t).is_some());
    assert_eq!(env.sink.count_of(BugKind::WorkerDied), 0);
    workers::send_message(&fresh, t, "after restart").await.unwrap();
    env.wait_events(t, 4).await;
    assert_eq!(env.engine.names().len(), 2);
    let row_state: String = sqlx::query_scalar("SELECT state FROM workers WHERE id = 2").fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(row_state, "dead");
}

#[tokio::test]
async fn the_gauge_reads_the_main_sessions_last_turn_and_survives_a_restart() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.set_context("nier-1", "claude-opus-5-5", 420_997);
    let sub = EngineEventKind::Usage { model: "claude-haiku-4-5".into(), input: 2, cache_write: 0, cache_read: 184_000, output: 5, message_id: "s".into() };
    env.engine.push("nier-1", sub);
    for _ in 0..200 {
        if env.state.workers.get(t).unwrap().status_for_tests().context_tokens == 184_002 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let live = nier::services::live::meta_of(&env.state, &env.state.workers.get(t).unwrap()).await;
    assert_eq!((live.ctx_used, live.ctx_size, live.ctx_pct), (420_997, 1_000_000, 42.0));
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    let again = nier::services::live::meta_of(&fresh, &fresh.workers.get(t).unwrap()).await;
    assert_eq!((again.ctx_used, again.ctx_size, again.ctx_pct), (420_997, 1_000_000, 42.0));
}

#[tokio::test]
async fn a_status_line_figure_is_kept_when_the_transcript_says_it_was_just_compacted() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    let running = env.state.workers.get(t).unwrap();
    let status = nier::services::live::estimate_meta("claude-code", "claude-opus-5-5", "medium", 30_000, Some(1_000_000));
    workers::set_meta(&env.state, t, running.worker_id, status, 30_000);
    env.engine.set_context("nier-1", "", 0);
    let meta = nier::services::live::meta_of(&env.state, &running).await;
    assert_eq!((meta.ctx_used, meta.ctx_pct), (30_000, 3.0));
    env.engine.set_context("nier-1", "claude-opus-5-5", 41_000);
    let meta = nier::services::live::meta_of(&env.state, &running).await;
    assert_eq!((meta.ctx_used, meta.ctx_pct), (41_000, 4.0));
}

#[tokio::test]
async fn an_engine_without_a_transcript_reader_is_never_asked_for_its_context() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    let running = env.state.workers.get(t).unwrap();
    nier::services::live::meta_of(&env.state, &running).await;
    nier::services::live::context_tokens(&env.state, &running).await;
    assert_eq!(env.engine.context_reads(), 0);
}

#[tokio::test]
async fn rebuild_reports_died_only_when_mid_turn() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    say(&env, t, "unanswered").await;
    env.engine.die("nier-1");
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    assert_eq!(fresh.workers.len(), 0);
    assert_eq!(env.sink.count_of(BugKind::WorkerDied), 1);
}

#[tokio::test]
async fn unknown_transcript_type_and_unreadable_report_bugs_once_per_kind() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    for _ in 0..2 {
        env.engine.push("nier-1", EngineEventKind::Unknown { kind: "weird".into() });
    }
    env.engine.push("nier-1", EngineEventKind::Unreadable { message: "boom".into() });
    common::wait_for("both transcript bugs reported", async || {
        env.sink.count_of(BugKind::TranscriptUnreadable) == 1 && env.sink.count_of(BugKind::TranscriptUnknownType) >= 1
    })
    .await;
    assert!(env.sink.count_of(BugKind::TranscriptUnknownType) >= 1);
    assert_eq!(env.events(t).await.len(), 2);
}

#[tokio::test]
async fn interrupt_needs_a_worker() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    assert_eq!(s, 409);
    say(&env, t, "hi").await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn pasted_user_message_is_shown_once_and_internal_turns_stay_hidden() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.engine.set_silent(true);
    say(&env, t, "my words").await;
    env.engine.push("nier-1", K::UserText { text: format!("{} handoff", nier::engine::INTERNAL_MARKER) });
    env.engine.push("nier-1", K::AssistantText { text: "saved".into(), message_id: None, stop_reason: None });
    env.engine.push("nier-1", K::UserText { text: "next real".into() });
    env.engine.push("nier-1", K::AssistantText { text: "visible reply".into(), message_id: None, stop_reason: None });
    let events = env.wait_events(t, 3).await;
    assert_eq!(kinds(&events), vec!["user_text:my words", "user_text:next real", "assistant_text:visible reply"]);
}

#[tokio::test]
async fn a_bang_command_is_shown_once_with_its_output_and_cwd() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.engine.set_silent(true);
    say(&env, t, "!git status").await;
    env.engine.push("nier-1", K::ShellOutput { stdout: String::new(), stderr: "fatal: not a git repository\n".into(), cwd: Some("/topics/75".into()) });
    let events = env.wait_events(t, 2).await;
    assert_eq!(kinds(&events), vec!["user_text:!git status", "shell_output:"]);
    assert_eq!(events[1]["body"], json!({"stdout": "", "stderr": "fatal: not a git repository\n", "cwd": "/topics/75"}));
}

#[tokio::test]
async fn interrupt_notice_ends_the_turn_so_the_worker_can_be_swapped() {
    use nier::engine::EngineEventKind as K;
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "go").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", K::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({}) });
    env.engine.push("nier-1", K::UserText { text: "[Request interrupted by user for tool use]".into() });
    env.wait_events(t, 4).await;
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
}

#[tokio::test]
async fn task_notification_after_the_final_reply_does_not_start_a_turn_and_is_hidden() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "go").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", K::HarnessText { text: "<task-notification>\n<output-file>/tmp/x.output</output-file>\n</task-notification>".into() });
    env.engine.push("nier-1", K::UserText { text: "marker".into() });
    env.wait_events(t, 3).await;
    env.engine.push("nier-1", K::AssistantText { text: "done".into(), message_id: None, stop_reason: None });
    env.wait_events(t, 4).await;
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(snap[t.to_string()]["state"], "warm");
    let events = env.events(t).await;
    assert!(!events.iter().any(|e| e["body"]["text"].as_str().is_some_and(|x| x.contains("task-notification") || x.contains("/tmp/x.output"))), "{events:?}");
    let internal: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND kind = 'harness' AND internal = 1").bind(t).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(internal, 1);
}

#[tokio::test]
async fn a_long_multi_line_message_written_with_a_pasted_content_wrapper_is_claimed_as_its_echo() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let long = format!("You sort the sessions.\n\nRead the inputs.\n{}\nWhen every group has a proposal, reply: finished.", "line of instructions\n".repeat(80));
    say(&env, t, &long).await;
    let events = env.wait_events(t, 2).await;
    assert_eq!(events.iter().map(|e| e["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["user_text", "assistant_text"]);
    assert_eq!(env.events(t).await.len(), 2);
    let unclaimed: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ? AND kind = 'user_text' AND internal = 0 AND source_uuid IS NULL").bind(t).fetch_one(&env.state.pool).await.unwrap();
    assert_eq!(unclaimed, 0);
}

#[tokio::test]
async fn interrupt_notice_is_a_notice_event_and_live_state_is_reported() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["threads"][0]["live"], "idle");
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["threads"][0]["live"], "your_turn");
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(snap[t.to_string()]["turn"], true);
    assert_eq!(snap[t.to_string()]["state"], "warm");
    env.engine.push("nier-1", K::UserText { text: "[Request interrupted by user]".into() });
    let events = env.wait_events(t, 3).await;
    assert_eq!(events[2]["kind"], "notice");
    assert_eq!(events[2]["role"], "system");
    env.call("POST", &format!("/api/threads/{t}/done"), None).await;
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["threads"][0]["live"], "done");
}

#[tokio::test]
async fn activity_shows_verb_elapsed_tokens_and_tools_of_the_live_turn() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let (s, v) = env.call("GET", &format!("/api/threads/{t}/activity"), None).await;
    assert_eq!((s.as_u16(), v.is_null()), (200, true));
    say(&env, t, "go").await;
    env.wait_events(t, 2).await;
    let (_, v) = env.call("GET", &format!("/api/threads/{t}/activity"), None).await;
    assert!(v.is_null());
    let mut rx = env.state.bus.subscribe();
    env.engine.set_silent(true);
    say(&env, t, "run the tests").await;
    env.engine.push("nier-1", K::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "cargo test"}) });
    env.engine.push("nier-1", K::Usage { model: "m".into(), input: 5, cache_write: 0, cache_read: 100, output: 1200, message_id: "m1".into() });
    env.engine.push("nier-1", K::Usage { model: "m".into(), input: 5, cache_write: 0, cache_read: 100, output: 3000, message_id: "m2".into() });
    for _ in 0..200 {
        let (_, v) = env.call("GET", &format!("/api/threads/{t}/activity"), None).await;
        if v["tokens"] == 4200 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    let (_, v) = env.call("GET", &format!("/api/threads/{t}/activity"), None).await;
    assert_eq!(v["running"], true);
    assert_eq!(v["verb"], "Running cargo test");
    assert_eq!(v["tokens"], 4200);
    assert!(v["elapsed_ms"].as_i64().unwrap() >= 60);
    assert_eq!(v["tools"][0]["running"], true);
    assert_eq!(v["tools"][0]["arg"], "cargo test");
    let mut saw_stream = false;
    while let Ok(m) = rx.try_recv() {
        if let nier::services::stream::StreamMsg::Activity(a) = m
            && a.verb == "Running cargo test"
        {
            saw_stream = true;
        }
    }
    assert!(saw_stream);
    env.engine.push("nier-1", K::ToolResult { tool_use_id: "t1".into(), content: "ok\nall passed".into(), is_error: false });
    env.engine.push("nier-1", K::AssistantText { text: "done".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.wait_events(t, 6).await;
    for _ in 0..100 {
        let (_, v) = env.call("GET", &format!("/api/threads/{t}/activity"), None).await;
        if v.is_null() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("activity never ended");
}

#[tokio::test]
async fn worker_is_started_with_the_topic_scratch_and_the_shared_repos_as_extra_dirs() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hello").await;
    env.wait_events(t, 2).await;
    let spec = env.engine.spec("nier-1").unwrap();
    assert_eq!(spec.extra_dirs.len(), 2);
    assert!(spec.extra_dirs[0].starts_with(&env.state.config.scratch_dir));
    assert_eq!(spec.extra_dirs[1], env.state.config.repos_dir);
    assert!(spec.extra_dirs.iter().all(|d| d.is_dir()));
    assert!(!spec.cwd.starts_with(&spec.extra_dirs[0]));
}

fn bash(id: &str, background: bool) -> EngineEventKind {
    EngineEventKind::ToolCall { id: id.into(), name: "Bash".into(), input: json!({"command": "sleep 60", "run_in_background": background}) }
}

#[tokio::test]
async fn ctrl_b_needs_a_foreground_bash() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let path = format!("/api/threads/{t}/background");
    let (s, _) = env.call("POST", &path, None).await;
    assert_eq!(s, 409);
    let (s, _) = env.call("POST", "/api/threads/999/background", None).await;
    assert_eq!(s, 404);
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "r".into(), name: "Read".into(), input: json!({"file_path": "a"}) });
    env.wait_events(t, 3).await;
    let (s, v) = env.call("POST", &path, None).await;
    assert_eq!(s, 409);
    assert_eq!(v["error"], "no command is running in the foreground");
    env.engine.push("nier-1", bash("b1", false));
    env.wait_events(t, 4).await;
    let confirm = async {
        env.wait_pressed("nier-1", 1).await;
        env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "b1".into(), content: "Command was manually backgrounded by user with ID: abc".into(), is_error: false });
    };
    let ((s, v), _) = tokio::join!(env.call("POST", &path, None), confirm);
    assert_eq!(s, 200);
    assert_eq!(v["backgrounded"], true);
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::CtrlB]);
    env.wait_events(t, 5).await;
    let (s, _) = env.call("POST", &path, None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn ctrl_b_ignores_a_bash_that_started_in_the_background() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", bash("b1", true));
    env.wait_events(t, 3).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/background"), None).await;
    assert_eq!(s, 409);
    assert!(env.engine.pressed("nier-1").is_empty());
}

#[tokio::test]
async fn ctrl_b_is_refused_on_pi() {
    let env = common::env().await;
    let (_, tp) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let t = tp["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-pi-1", bash("b1", false));
    env.wait_events(t, 3).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/background"), None).await;
    assert_eq!(s, 409);
    assert_eq!(v["error"], "pi has no background commands");
    assert!(env.engine.pressed("nier-pi-1").is_empty());
}

#[tokio::test]
async fn message_route_answers_before_the_worker_has_started() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.engine.set_hold_start(true);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hello"}))).await;
    assert_eq!(s, 200);
    assert!(env.engine.names().is_empty());
    let events = env.events(t).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], v["event_id"]);
    assert_eq!(events[0]["body"]["delivery"], "queued");
    env.engine.set_hold_start(false);
    let done = env.wait_delivery(t, v["event_id"].as_i64().unwrap(), "delivered").await;
    assert_eq!(done["body"]["text"], "hello");
    env.wait_events(t, 2).await;
    assert_eq!(env.engine.sent("nier-1").last().unwrap(), "hello");
}

#[tokio::test]
async fn messages_are_delivered_in_order() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.engine.set_start_delay(std::time::Duration::from_millis(300));
    let mut ids = Vec::new();
    for text in ["one", "two", "three"] {
        let (s, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": text}))).await;
        assert_eq!(s, 200);
        ids.push(v["event_id"].as_i64().unwrap());
    }
    for id in &ids {
        env.wait_delivery(t, *id, "delivered").await;
    }
    let sent = env.engine.sent("nier-1");
    assert_eq!(&sent[1..], ["one", "two", "three"]);
    assert_eq!(env.engine.names().len(), 1);
    assert!(env.sink.kinds().is_empty(), "{:?}", env.sink.kinds());
}

#[tokio::test]
async fn a_delivery_message_is_streamed_with_its_state() {
    use nier::services::stream::StreamMsg;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let mut rx = env.state.bus.subscribe();
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    let id = v["event_id"].as_i64().unwrap();
    let mut got = None;
    for _ in 0..200 {
        match tokio::time::timeout(std::time::Duration::from_millis(50), rx.recv()).await {
            Ok(Ok(StreamMsg::Delivery { thread_id, event_id, state, error })) if event_id == id && state == "delivered" => {
                got = Some((thread_id, state, error));
                break;
            }
            _ => {}
        }
    }
    assert_eq!(got, Some((t, "delivered".to_string(), None)));
    let flat = serde_json::to_value(StreamMsg::Delivery { thread_id: t, event_id: id, state: "failed".into(), error: Some("x".into()) }).unwrap();
    assert_eq!(flat, json!({"type": "delivery", "thread_id": t, "event_id": id, "state": "failed", "error": "x"}));
}

async fn failed_message(env: &common::Env) -> (i64, i64) {
    let t = env.new_thread("job").await;
    env.engine.set_block_start(true);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "please do it"}))).await;
    assert_eq!(s, 200);
    let id = v["event_id"].as_i64().unwrap();
    env.wait_delivery(t, id, "failed").await;
    (t, id)
}

#[tokio::test]
async fn failed_delivery_is_marked_and_can_be_retried() {
    let env = common::env().await;
    let (t, id) = failed_message(&env).await;
    let failed = env.wait_delivery(t, id, "failed").await;
    assert!(failed["body"]["error"].as_str().unwrap().contains("worker did not start"), "{failed}");
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/messages/{id}/retry"), None).await;
    assert_eq!((s.as_u16(), v), (200, json!({"queued": true})));
    let again = env.wait_delivery(t, id, "failed").await;
    assert!(again["body"]["error"].is_string());
    env.engine.set_block_start(false);
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages/{id}/retry"), None).await;
    assert_eq!(s, 200);
    let done = env.wait_delivery(t, id, "delivered").await;
    assert!(done["body"]["error"].is_null(), "{done}");
    let events = env.wait_events(t, 2).await;
    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["body"]["text"], "echo: please do it");
    assert_eq!(env.engine.sent("nier-3").last().unwrap(), "please do it");
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/messages/{id}/retry"), None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("only a message that failed can be retried")));
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages/99999/retry"), None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages/{}/retry", events[1]["id"]), None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn withdraw_hides_a_failed_message() {
    let env = common::env().await;
    let (t, id) = failed_message(&env).await;
    let (s, v) = env.call("DELETE", &format!("/api/threads/{t}/messages/{id}"), None).await;
    assert_eq!((s.as_u16(), v), (200, json!({"withdrawn": true})));
    assert!(env.events(t).await.is_empty());
    let (_, hits) = env.call("GET", "/api/search?q=please", None).await;
    assert!(hits.as_array().unwrap().is_empty(), "{hits}");
    let (s, _) = env.call("DELETE", &format!("/api/threads/{t}/messages/{id}"), None).await;
    assert_eq!(s, 404);
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages/{id}/retry"), None).await;
    assert_eq!(s, 404);
    env.engine.set_block_start(false);
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "fine"}))).await;
    env.wait_delivery(t, v["event_id"].as_i64().unwrap(), "delivered").await;
    let (s, v) = env.call("DELETE", &format!("/api/threads/{t}/messages/{}", v["event_id"]), None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("only a message that failed can be withdrawn")));
}

#[tokio::test]
async fn a_failed_message_does_not_block_the_next_one_and_is_not_reported_undelivered() {
    let env = common::env().await;
    let (t, _) = failed_message(&env).await;
    env.engine.set_block_start(false);
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "next"}))).await;
    env.wait_delivery(t, v["event_id"].as_i64().unwrap(), "delivered").await;
    env.wait_events(t, 3).await;
    let report = workers::sweep_once(&env.state, nier::db::now_ms() + 3_600_000).await;
    assert_eq!(report.undelivered, 0);
}

#[tokio::test]
async fn ctrl_b_that_claude_code_ignores_is_not_reported_as_done() {
    let env = common::env_with(|c| c.background_wait_ms = 150).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", bash("b1", false));
    env.wait_events(t, 3).await;
    let began = std::time::Instant::now();
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/background"), None).await;
    assert_eq!(s, 409);
    assert_eq!(v["error"], "Claude Code accepts Ctrl+B only after the command has run a few seconds; try again");
    assert!(began.elapsed() >= std::time::Duration::from_millis(150));
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::CtrlB]);
}

#[tokio::test]
async fn ctrl_b_on_an_old_command_presses_again_once_before_giving_up() {
    let env = common::env_with(|c| c.background_wait_ms = 100).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", bash("b1", false));
    env.wait_events(t, 3).await;
    let running = env.state.workers.get(t).unwrap();
    for v in running.status_for_tests().fg_bash.values_mut() {
        *v = nier::db::now_ms() - 20_000;
    }
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/background"), None).await;
    assert_eq!(s, 409);
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::CtrlB, nier::engine::Key::CtrlB]);
}

async fn first_message_waits_for_the_bootstrap_turn(engine: &str, worker: &str) {
    first_message_waits_for_the_end_of_the_bootstrap_turn(engine, worker, EngineEventKind::TurnEnd).await;
}

async fn first_message_waits_for_the_end_of_the_bootstrap_turn(engine: &str, worker: &str, end: EngineEventKind) {
    let env = common::env_with(|c| c.bootstrap_wait_ms = 60_000).await;
    let t = env.new_thread("job").await;
    if engine != "claude-code" {
        env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": engine}))).await;
    }
    env.engine.set_hold_turn_end(true);
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "first words"}))).await;
    let id = v["event_id"].as_i64().unwrap();
    env.wait_sent(worker, 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(env.engine.sent(worker).len(), 1);
    assert_eq!(env.wait_delivery(t, id, "queued").await["body"]["delivery"], "queued");
    env.engine.push(worker, end);
    env.wait_delivery(t, id, "delivered").await;
    assert_eq!(env.engine.sent(worker)[1], "first words");
}

#[tokio::test]
async fn an_interrupted_bootstrap_turn_releases_the_first_message() {
    let interrupted = || EngineEventKind::UserText { text: nier::engine::codex::wire::INTERRUPTED.into() };
    first_message_waits_for_the_end_of_the_bootstrap_turn("codex", "nier-codex-1", interrupted()).await;
    first_message_waits_for_the_end_of_the_bootstrap_turn("claude-code", "nier-1", interrupted()).await;
}

async fn hold_env(engine: &str) -> (common::Env, i64) {
    let env = common::env_with(|c| c.bootstrap_wait_ms = 60_000).await;
    let t = env.new_thread("job").await;
    if engine != "claude-code" {
        env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": engine}))).await;
    }
    env.engine.set_hold_turn_end(true);
    (env, t)
}

async fn post_message(env: &common::Env, t: i64, text: &str) -> i64 {
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": text}))).await;
    v["event_id"].as_i64().unwrap()
}

async fn assert_held(env: &common::Env, t: i64, id: i64) {
    let e = env.wait_delivery(t, id, "failed").await;
    assert_eq!(e["body"]["error"], nier::services::conversation::WHY_INTERRUPTED_START);
}

async fn interrupt_during_bootstrap_holds_the_waiting_message_on(engine: &str, worker: &str, line: &str) {
    let (env, t) = hold_env(engine).await;
    let id = post_message(&env, t, "first words").await;
    env.wait_sent(worker, 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    assert_eq!(s, 200);
    env.wait_pressed(worker, 1).await;
    env.engine.push(worker, EngineEventKind::UserText { text: line.into() });
    assert_held(&env, t, id).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(env.engine.sent(worker).len(), 1);
    let (_, v) = env.call("GET", &format!("/api/threads/{t}/activity"), None).await;
    assert!(v.is_null());
    assert_eq!(worker_state(&env, t).await, "warm");
}

#[tokio::test]
async fn interrupt_during_bootstrap_holds_the_waiting_message() {
    interrupt_during_bootstrap_holds_the_waiting_message_on("claude-code", "nier-1", "[Request interrupted by user]").await;
    interrupt_during_bootstrap_holds_the_waiting_message_on("codex", "nier-codex-1", nier::engine::codex::wire::INTERRUPTED).await;
}

#[tokio::test]
async fn interrupt_during_bootstrap_holds_every_queued_message() {
    let (env, t) = hold_env("claude-code").await;
    let first = post_message(&env, t, "one").await;
    let second = post_message(&env, t, "two").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    env.engine.push("nier-1", EngineEventKind::UserText { text: "[Request interrupted by user]".into() });
    assert_held(&env, t, first).await;
    assert_held(&env, t, second).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(env.engine.sent("nier-1").len(), 1);
}

#[tokio::test]
async fn a_message_after_a_held_interrupt_is_sent() {
    let (env, t) = hold_env("claude-code").await;
    let id = post_message(&env, t, "first words").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    env.engine.push("nier-1", EngineEventKind::UserText { text: "[Request interrupted by user]".into() });
    assert_held(&env, t, id).await;
    let next = post_message(&env, t, "second try").await;
    env.wait_delivery(t, next, "delivered").await;
    assert_eq!(env.engine.sent("nier-1")[1], "second try");
}

#[tokio::test]
async fn retrying_a_held_message_sends_it() {
    let (env, t) = hold_env("claude-code").await;
    let id = post_message(&env, t, "first words").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    env.engine.push("nier-1", EngineEventKind::UserText { text: "[Request interrupted by user]".into() });
    assert_held(&env, t, id).await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages/{id}/retry"), None).await;
    assert_eq!(s, 200);
    env.wait_delivery(t, id, "delivered").await;
    assert_eq!(env.engine.sent("nier-1")[1], "first words");
}

#[tokio::test]
async fn interrupt_during_bootstrap_without_engine_line_does_not_wait() {
    let (env, t) = hold_env("claude-code").await;
    let id = post_message(&env, t, "first words").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let began = std::time::Instant::now();
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    assert_held(&env, t, id).await;
    assert!(began.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(env.engine.sent("nier-1").len(), 1);
}

async fn settle_env() -> (common::Env, i64, i64) {
    let env = common::env_with(|c| c.background_wait_ms = 200).await;
    let t = env.new_thread("job").await;
    say(&env, t, "warm up").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    let id = post_message(&env, t, "hello there").await;
    env.wait_sent("nier-1", 3).await;
    env.wait_delivery(t, id, "delivered").await;
    (env, t, id)
}

async fn worker_is_working(env: &common::Env, t: i64) -> bool {
    let (_, v) = env.call("GET", &format!("/api/threads/{t}/activity"), None).await;
    !v.is_null()
}

#[tokio::test]
async fn a_second_escape_before_the_first_token_settles_the_turn() {
    let (env, t, id) = settle_env().await;
    assert!(worker_is_working(&env, t).await);
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text("hello there".into()));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    let e = env.wait_delivery(t, id, "failed").await;
    assert_eq!(e["body"]["error"], "not sent: interrupted before the agent read it");
    assert_eq!(e["body"]["error"], nier::services::conversation::WHY_INTERRUPTED_BEFORE_READ);
    assert!(!worker_is_working(&env, t).await);
    assert_eq!(worker_state(&env, t).await, "warm");
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape, nier::engine::Key::ClearInput(2)]);
}

#[tokio::test]
async fn a_multi_line_message_given_back_clears_every_line() {
    let env = common::env_with(|c| c.background_wait_ms = 200).await;
    let t = env.new_thread("job").await;
    say(&env, t, "warm up").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    let id = post_message(&env, t, "alpha\nbeta\ngamma").await;
    env.wait_delivery(t, id, "delivered").await;
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text("alpha\nbeta\ngamma".into()));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    env.wait_delivery(t, id, "failed").await;
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape, nier::engine::Key::ClearInput(6)]);
}

#[tokio::test]
async fn a_box_that_empties_late_still_gives_the_message_back() {
    let (env, t, id) = settle_env().await;
    env.engine.set_clear_delay_ms(300);
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text("hello there".into()));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    let e = env.wait_delivery(t, id, "failed").await;
    assert_eq!(e["body"]["error"], nier::services::conversation::WHY_INTERRUPTED_BEFORE_READ);
    assert!(!worker_is_working(&env, t).await);
}

#[tokio::test]
async fn a_message_is_not_failed_while_the_box_still_holds_its_text() {
    let (env, t, id) = settle_env().await;
    env.engine.set_clear_ignored(true);
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text("hello there".into()));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(env.wait_delivery(t, id, "delivered").await["body"]["delivery"], "delivered");
    assert!(worker_is_working(&env, t).await);
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape, nier::engine::Key::ClearInput(2)]);
}

#[tokio::test]
async fn a_settle_waits_for_the_delivery_in_front_of_it() {
    let env = common::env_with(|c| c.bootstrap_wait_ms = 60_000).await;
    let t = env.new_thread("job").await;
    env.engine.set_hold_turn_end(true);
    env.engine.set_silent(true);
    let first = post_message(&env, t, "first words").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text(String::new()));
    let running = env.state.workers.get(t).unwrap();
    let (worker_id, seen) = (running.worker_id, running.read(|s| s.last_activity));
    nier::services::delivery::enqueue(&env.state, t, nier::services::delivery::Job::Settle { worker_id, seen });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(worker_is_working(&env, t).await);
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.wait_delivery(t, first, "delivered").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(env.engine.pressed("nier-1").is_empty());
    assert!(worker_is_working(&env, t).await);
}

#[tokio::test]
async fn a_normal_interrupt_is_unchanged() {
    let (env, t, id) = settle_env().await;
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text("hello there".into()));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    env.engine.push("nier-1", EngineEventKind::UserText { text: "[Request interrupted by user]".into() });
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(env.wait_delivery(t, id, "delivered").await["body"]["delivery"], "delivered");
    assert!(!worker_is_working(&env, t).await);
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape]);
}

#[tokio::test]
async fn settle_does_nothing_when_the_box_holds_other_text() {
    let (env, t, id) = settle_env().await;
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text("something typed in the terminal".into()));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(env.wait_delivery(t, id, "delivered").await["body"]["delivery"], "delivered");
    assert!(worker_is_working(&env, t).await);
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape]);
}

#[tokio::test]
async fn settle_does_nothing_when_the_box_cannot_be_read() {
    let (env, t, id) = settle_env().await;
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(env.wait_delivery(t, id, "delivered").await["body"]["delivery"], "delivered");
    assert!(worker_is_working(&env, t).await);
}

#[tokio::test]
async fn an_interrupt_before_the_bootstrap_began_settles_when_the_box_is_empty() {
    let env = common::env_with(|c| {
        c.bootstrap_wait_ms = 60_000;
        c.background_wait_ms = 200;
    })
    .await;
    let t = env.new_thread("job").await;
    env.engine.set_hold_turn_end(true);
    env.engine.set_silent(true);
    let id = post_message(&env, t, "first words").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(worker_is_working(&env, t).await);
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text(String::new()));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    assert_held(&env, t, id).await;
    common::wait_for("the worker to settle", async || !worker_is_working(&env, t).await).await;
    assert_eq!(worker_state(&env, t).await, "warm");
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape]);
}

#[tokio::test]
async fn an_interrupt_with_an_empty_box_waits_while_the_panel_shows_activity() {
    let env = common::env_with(|c| {
        c.bootstrap_wait_ms = 60_000;
        c.background_wait_ms = 200;
    })
    .await;
    let t = env.new_thread("job").await;
    env.engine.set_hold_turn_end(true);
    env.engine.set_silent(true);
    let id = post_message(&env, t, "first words").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text(String::new()));
    env.engine.set_activity_shown("nier-1", true);
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    assert_held(&env, t, id).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(worker_is_working(&env, t).await);
}

#[tokio::test]
async fn an_interrupted_bootstrap_given_back_in_the_box_is_cleared_without_failing_a_message() {
    let env = common::env_with(|c| {
        c.bootstrap_wait_ms = 60_000;
        c.background_wait_ms = 200;
    })
    .await;
    let t = env.new_thread("job").await;
    env.engine.set_hold_turn_end(true);
    env.engine.set_silent(true);
    let id = post_message(&env, t, "first words").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let bootstrap = env.engine.sent("nier-1")[0].clone();
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text(bootstrap.clone()));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    assert_held(&env, t, id).await;
    common::wait_for("the worker to settle", async || !worker_is_working(&env, t).await).await;
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape, nier::engine::Key::ClearInput(2 * bootstrap.lines().count() as u16)]);
}

#[tokio::test]
async fn an_interrupted_bootstrap_shown_as_a_placeholder_is_cleared_without_failing_a_message() {
    let env = common::env_with(|c| {
        c.bootstrap_wait_ms = 60_000;
        c.background_wait_ms = 200;
    })
    .await;
    let t = env.new_thread("job").await;
    env.engine.set_hold_turn_end(true);
    env.engine.set_silent(true);
    let id = post_message(&env, t, "first words").await;
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let bootstrap = env.engine.sent("nier-1")[0].clone();
    let newlines = bootstrap.matches('\n').count();
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text(format!("[Pasted text #7 +{newlines} lines]")));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    assert_held(&env, t, id).await;
    common::wait_for("the worker to settle", async || !worker_is_working(&env, t).await).await;
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape, nier::engine::Key::ClearInput(2)]);
}

async fn app_message_shown_as_a_placeholder(extra: usize) -> (common::Env, i64, i64) {
    let (env, t, _) = settle_env().await;
    let text = format!("{}\nsecond line\nthird line\nfourth line\nfifth line", nier::engine::APP_LABEL);
    let id = nier::services::workers::send_from_app(&env.state, t, &text).await.unwrap().id;
    env.wait_delivery(t, id, "delivered").await;
    let sent = env.engine.sent("nier-1").last().unwrap().clone();
    let newlines = sent.matches('\n').count() + extra;
    env.engine.set_input_box("nier-1", nier::engine::InputBox::Text(format!("[Pasted text #3 +{newlines} lines]")));
    env.call("POST", &format!("/api/threads/{t}/interrupt"), None).await;
    (env, t, id)
}

#[tokio::test]
async fn an_app_message_shown_as_a_placeholder_is_cleared_and_given_back() {
    let (env, t, id) = app_message_shown_as_a_placeholder(0).await;
    let e = env.wait_delivery(t, id, "failed").await;
    assert_eq!(e["body"]["error"], nier::services::conversation::WHY_INTERRUPTED_BEFORE_READ);
    assert!(!worker_is_working(&env, t).await);
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape, nier::engine::Key::ClearInput(2)]);
}

#[tokio::test]
async fn a_placeholder_with_the_wrong_line_count_is_left_alone() {
    let (env, t, id) = app_message_shown_as_a_placeholder(3).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(env.wait_delivery(t, id, "delivered").await["body"]["delivery"], "delivered");
    assert!(worker_is_working(&env, t).await);
    assert_eq!(env.engine.pressed("nier-1"), vec![nier::engine::Key::Escape]);
}

#[tokio::test]
async fn results_sent_to_a_fresh_worker_wait_for_the_bootstrap_turn() {
    let env = common::env_with(|c| c.bootstrap_wait_ms = 5000).await;
    let t = env.new_thread("job").await;
    env.engine.set_hold_turn_end(true);
    let event = nier::services::conversation::Append { thread_id: t, kind: "user_text", role: "user", body: json!({"text": "results"}), internal: false, source_uuid: None, ts: None };
    let state = env.state.clone();
    let send = tokio::spawn(async move { workers::send_raw(&state, t, "results", event).await.map(|_| ()) });
    env.wait_sent("nier-1", 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(env.engine.sent("nier-1").len(), 1);
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    send.await.unwrap().unwrap();
    assert_eq!(env.engine.sent("nier-1")[1], "results");
}

#[tokio::test]
async fn a_message_to_a_fresh_worker_waits_for_the_bootstrap_turn_to_end() {
    first_message_waits_for_the_bootstrap_turn("claude-code", "nier-1").await;
}

#[tokio::test]
async fn a_message_to_a_fresh_pi_worker_waits_for_the_bootstrap_turn_to_end() {
    first_message_waits_for_the_bootstrap_turn("pi", "nier-pi-1").await;
}

#[tokio::test]
async fn a_message_to_a_fresh_codex_worker_waits_for_the_bootstrap_turn_to_end() {
    first_message_waits_for_the_bootstrap_turn("codex", "nier-codex-1").await;
}

#[tokio::test]
async fn a_lost_bootstrap_turn_end_does_not_block_the_message_forever() {
    let env = common::env_with(|c| c.bootstrap_wait_ms = 200).await;
    let t = env.new_thread("job").await;
    env.engine.set_hold_turn_end(true);
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hello"}))).await;
    env.wait_delivery(t, v["event_id"].as_i64().unwrap(), "delivered").await;
}

#[tokio::test]
async fn a_reply_is_unread_until_the_thread_is_marked_read_and_stays_read() {
    let env = common::env().await;
    let t = env.new_thread("readme").await;
    say(&env, t, "hello").await;
    env.wait_events(t, 2).await;
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(snap[t.to_string()]["turn"], true);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/read"), Some(serde_json::json!({}))).await;
    assert_eq!(s, 200, "{v}");
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(snap[t.to_string()]["turn"], false);
    let (_, v) = env.call("POST", &format!("/api/threads/{t}/read"), Some(serde_json::json!({"seq": 0}))).await;
    assert!(v["read_seq"].as_i64().unwrap() > 0);
    say(&env, t, "again").await;
    env.wait_events(t, 4).await;
    let (_, snap) = env.call("GET", "/api/workers", None).await;
    assert_eq!(snap[t.to_string()]["turn"], true);
    let (s, _) = env.call("POST", "/api/threads/999/read", Some(serde_json::json!({}))).await;
    assert_eq!(s, 404);
}

async fn pasted_without_echo(env: &common::Env, t: i64, text: &str) -> i64 {
    let ev = nier::services::conversation::append(&env.state, nier::services::conversation::Append { thread_id: t, kind: "user_text", role: "user", body: json!({"text": text, "delivery": "delivered"}), internal: false, source_uuid: None, ts: None })
        .await
        .unwrap()
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    ev.id
}

#[tokio::test]
async fn a_message_pasted_into_a_worker_that_died_is_handed_over_to_the_cold_worker() {
    let env = common::env_with(|c| c.undelivered_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "boot").await;
    env.wait_events(t, 2).await;
    let lost = pasted_without_echo(&env, t, "lost in the crash").await;
    env.engine.die("nier-1");
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms()).await.died, 1);
    say(&env, t, "next").await;
    env.wait_delivery(t, lost, "handed_over").await;
    assert!(env.engine.spec("nier-2").unwrap().bootstrap.unwrap().contains("lost in the crash"));
    common::wait_for("the reply to next", async || env.events(t).await.iter().any(|e| e["body"]["text"] == "echo: next")).await;
    workers::sweep_once(&env.state, nier::db::now_ms() + 10_000).await;
    assert_eq!(env.sink.count_of(BugKind::MessageNotDelivered), 0);
}

#[tokio::test]
async fn a_message_pasted_before_a_resume_restart_fails_with_a_retryable_error() {
    let env = common::env_with(|c| c.undelivered_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "boot").await;
    env.wait_events(t, 2).await;
    let lost = pasted_without_echo(&env, t, "never read").await;
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/model"), Some(json!({"effort": "high"}))).await;
    assert_eq!(s, 200);
    let failed = env.wait_delivery(t, lost, "failed").await;
    assert_eq!(failed["body"]["error"], "the agent restarted before reading this message; retry it");
    assert!(env.engine.spec("nier-2").unwrap().resume.is_some());
    workers::sweep_once(&env.state, nier::db::now_ms() + 10_000).await;
    assert_eq!(env.sink.count_of(BugKind::MessageNotDelivered), 0);
}

async fn with_background_shell(env: &common::Env, t: i64) {
    say(env, t, "start a server").await;
    env.wait_events(t, 2).await;
    env.engine.push("nier-1", bash("bg1", true));
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "bg1".into(), content: "Command running in background with ID: shell7".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::AssistantText { text: "it runs".into(), message_id: None, stop_reason: Some("end_turn".into()) });
    env.engine.push("nier-1", EngineEventKind::TurnEnd);
    env.wait_events(t, 5).await;
}

#[tokio::test]
async fn a_running_background_shell_keeps_the_worker_from_an_idle_swap_until_it_ends() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    with_background_shell(&env, t).await;
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 0);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "clear"}))).await;
    assert_eq!(s, 409, "{v}");
    env.engine.push("nier-1", EngineEventKind::HarnessText { text: "<task-notification>\n<task-id>shell7</task-id>\n<status>completed</status>\n</task-notification>".into() });
    for _ in 0..200 {
        if env.state.workers.get(t).unwrap().status_for_tests().bg_shells.iter().all(|b| b.ended.is_some()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
}

#[tokio::test]
async fn a_background_shell_delays_a_model_restart_to_after_the_turn() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    with_background_shell(&env, t).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/model"), Some(json!({"effort": "high"}))).await;
    assert_eq!((s.as_u16(), v["applies"].as_str()), (200, Some("after_turn")));
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/mode"), Some(json!({"mode": "plan"}))).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn a_running_background_sub_agent_keeps_the_worker_from_an_idle_swap() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    let folder = env.topic_folder("job").await;
    let sub = nier::engine::claude_code::subagents::subagents_dir(&env.state.config.claude_projects_dir, &folder, "session-nier-1");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("agent-a1.jsonl"), json!({"type": "user", "uuid": "u1", "timestamp": "2026-12-07T10:00:00.000Z", "message": {"content": "dig"}}).to_string() + "\n").unwrap();
    std::fs::write(sub.join("agent-a1.meta.json"), json!({"agentType": "Explore", "description": "dig", "requestNonInteractive": true, "finished": false}).to_string()).unwrap();
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 0);
    std::fs::write(sub.join("agent-a1.meta.json"), json!({"agentType": "Explore", "description": "dig", "requestNonInteractive": true, "finished": true}).to_string()).unwrap();
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
}

#[tokio::test]
async fn resume_full_restarts_the_swapped_session_with_its_whole_context() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    let path = format!("/api/threads/{t}/resume-full");
    let (s, v) = env.call("POST", &path, None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("there is no swapped session to resume")));
    say(&env, t, "remember 42").await;
    env.wait_events(t, 2).await;
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    let (s, v) = env.call("POST", &path, None).await;
    assert_eq!((s.as_u16(), v["resumed"].as_bool()), (202, Some(true)), "{v}");
    let spec = env.engine.spec("nier-2").unwrap();
    assert_eq!(spec.resume, Some(nier::engine::Resume { session: "session-nier-1".into(), fork: false }));
    assert_eq!(spec.bootstrap, None);
    let (s, v) = env.call("POST", &path, None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("the thread already runs that session")));
    let (s, _) = env.call("POST", "/api/threads/999/resume-full", None).await;
    assert_eq!(s, 404);
    env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "clear"}))).await;
    let (s, v) = env.call("POST", &path, None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("the conversation was cleared or rewound after the swap")));
}

#[tokio::test]
async fn resume_full_without_trust_keeps_the_live_worker() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember 42").await;
    env.wait_events(t, 2).await;
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    say(&env, t, "again").await;
    env.wait_events(t, 4).await;
    env.idle(t).await;
    let live = env.engine.names();
    std::fs::write(&env.state.config.claude_json_path, r#"{"projects":{}}"#).unwrap();
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/resume-full"), None).await;
    assert_eq!(s.as_u16(), 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("nier migrate trust"), "{v}");
    assert!(env.state.workers.get(t).is_some());
    assert_eq!(env.engine.names(), live);
}

#[tokio::test]
async fn restart_resume_without_trust_keeps_the_live_worker() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.idle(t).await;
    std::fs::write(&env.state.config.claude_json_path, r#"{"projects":{}}"#).unwrap();
    let err = workers::restart_resume(&env.state, t).await.unwrap_err();
    assert!(matches!(err, nier::error::ServiceError::Conflict(_)), "{err}");
    assert!(env.state.workers.get(t).is_some());
    assert_eq!(env.engine.names(), vec!["nier-1".to_string()]);
}

#[tokio::test]
async fn resume_full_is_refused_for_an_engine_without_resume() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let (_, tp) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let t = tp["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.idle(t).await;
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/resume-full"), None).await;
    assert_eq!((s.as_u16(), v["error"].as_str()), (409, Some("pi cannot resume a session")));
}

#[tokio::test]
async fn claude_code_wording_that_no_longer_matches_is_reported_as_drift() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "go").await;
    env.wait_events(t, 2).await;
    let drift = |what: &str| env.sink.reports.lock().unwrap().iter().filter(|r| r.kind == BugKind::EngineWordingDrift && r.fingerprint.ends_with(what)).count();
    env.engine.push("nier-1", bash("bg1", true));
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "bg1".into(), content: "Started in the background as shell 9".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::ToolCall { id: "tc1".into(), name: "TaskCreate".into(), input: json!({"subject": "write tests"}) });
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "tc1".into(), content: "Created task 1".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::HarnessText { text: "<task-notification>\n<id>9</id>\n<state>done</state>\n</task-notification>".into() });
    env.wait_events(t, 6).await;
    common::wait_for("the task-notification drift report", async || drift(":task-notification") == 1).await;
    assert_eq!((drift(":background-start"), drift(":task-create"), drift(":task-notification")), (1, 1, 1));
    env.engine.push("nier-1", bash("bg2", true));
    env.engine.push("nier-1", EngineEventKind::ToolResult { tool_use_id: "bg2".into(), content: "Command running in background with ID: ok2".into(), is_error: false });
    env.engine.push("nier-1", EngineEventKind::HarnessText { text: "<task-notification>\n<task-id>ok2</task-id>\n<status>completed</status>\n</task-notification>".into() });
    env.wait_events(t, 8).await;
    env.drain("nier-1", t).await;
    assert_eq!(env.sink.count_of(BugKind::EngineWordingDrift), 3, "the known wording is not drift");
}

async fn worker_state(env: &common::Env, t: i64) -> String {
    let (_, v) = env.call("GET", "/api/workers", None).await;
    v[t.to_string()]["state"].as_str().unwrap_or("none").to_string()
}

#[tokio::test]
async fn a_turn_that_ends_without_a_closing_reply_leaves_the_worker_warm() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.set_silent(true);
    let mut rx = env.state.bus.subscribe();
    say(&env, t, "go").await;
    env.engine.push("nier-1", K::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "ls"}) });
    env.engine.push("nier-1", K::ToolResult { tool_use_id: "t1".into(), content: "a".into(), is_error: false });
    env.engine.push("nier-1", K::TurnEnd);
    env.wait_events(t, 5).await;
    let mut last = None;
    common::wait_for("a warm state for the thread on the bus", async || {
        while let Ok(m) = rx.try_recv() {
            if let nier::services::stream::StreamMsg::Worker { thread_id, state } = m
                && thread_id == t
            {
                last = Some(state);
            }
        }
        last.as_deref() == Some("warm")
    })
    .await;
    assert_eq!(worker_state(&env, t).await, "warm");
}

#[tokio::test]
async fn a_worker_marked_dead_sends_no_working_state_for_its_thread_afterwards() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.engine.die("nier-1");
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms()).await.died, 1);
    let mut rx = env.state.bus.subscribe();
    env.engine.push("nier-1", K::UserText { text: "late line".into() });
    env.engine.push("nier-1", K::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "ls"}) });
    env.wait_events(t, 4).await;
    env.drain("nier-1", t).await;
    assert_eq!(worker_state(&env, t).await, "none");
    while let Ok(m) = rx.try_recv() {
        if let nier::services::stream::StreamMsg::Worker { thread_id, state } = m {
            assert!(thread_id != t, "a dead worker sent state {state} for thread {t}");
        }
    }
}

#[tokio::test]
async fn a_burst_of_engine_lines_writes_the_worker_activity_once() {
    use nier::engine::EngineEventKind as K;
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.engine.set_silent(true);
    say(&env, t, "start").await;
    env.wait_events(t, 1).await;
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    sqlx::query("UPDATE workers SET last_activity = 0").execute(&env.state.pool).await.unwrap();
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&env.state.pool).await.unwrap();
    let mut reader = env.state.pool.acquire().await.unwrap();
    sqlx::query("BEGIN").execute(&mut *reader).await.unwrap();
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workers").fetch_one(&mut *reader).await.unwrap();
    for i in 0..10 {
        env.engine.push("nier-1", K::ContextWindow { tokens: 1000 + i });
    }
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let (_, log, _): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(PASSIVE)").fetch_one(&env.state.pool).await.unwrap();
    sqlx::query("ROLLBACK").execute(&mut *reader).await.unwrap();
    drop(reader);
    let last: i64 = sqlx::query_scalar("SELECT last_activity FROM workers").fetch_one(&env.state.pool).await.unwrap();
    assert!(last > 0);
    assert!(log < 3, "wal frames after 11 engine lines: {log}");
}

fn resume_markers(events: &[serde_json::Value]) -> usize {
    events.iter().filter(|e| e["kind"] == "marker" && e["body"]["kind"] == "resume").count()
}

#[tokio::test]
async fn a_message_within_the_cache_ttl_after_a_swap_resumes_the_real_session() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember 42").await;
    env.wait_events(t, 2).await;
    env.engine.set_session_read("session-nier-1", "claude-opus-5-5", 100_000, Some(nier::db::now_ms()));
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    say(&env, t, "what was it").await;
    let spec = env.engine.spec("nier-2").unwrap();
    assert_eq!(spec.resume, Some(nier::engine::Resume { session: "session-nier-1".into(), fork: false }));
    assert_eq!(spec.bootstrap, None);
    let events = env.events(t).await;
    assert_eq!(resume_markers(&events), 1);
    let marker = events.iter().find(|e| e["body"]["kind"] == "resume").unwrap();
    assert_eq!(marker["body"]["text"], "Resumed the full session");
}

#[tokio::test]
async fn a_message_after_the_cache_ttl_starts_cold_with_the_summary() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember 42").await;
    env.wait_events(t, 2).await;
    let old = nier::db::now_ms() - nier::services::warming::CACHE_TTL_MS - 60_000;
    env.engine.set_session_read("session-nier-1", "claude-opus-5-5", 100_000, Some(old));
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    say(&env, t, "what was it").await;
    let spec = env.engine.spec("nier-2").unwrap();
    assert_eq!(spec.resume, None);
    assert!(spec.bootstrap.is_some());
    assert_eq!(resume_markers(&env.events(t).await), 0);
}

#[tokio::test]
async fn a_large_context_starts_cold_even_while_the_cache_is_warm() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember 42").await;
    env.wait_events(t, 2).await;
    env.engine.set_session_read("session-nier-1", "claude-opus-5-5", 900_000, Some(nier::db::now_ms()));
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    say(&env, t, "what was it").await;
    assert!(env.engine.spec("nier-2").unwrap().bootstrap.is_some());
}

#[tokio::test]
async fn a_dead_worker_within_the_cache_ttl_resumes_its_session() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember 42").await;
    env.wait_events(t, 2).await;
    env.engine.set_session_read("session-nier-1", "claude-opus-5-5", 50_000, Some(nier::db::now_ms()));
    env.engine.kill("nier-1").await.unwrap();
    say(&env, t, "still there").await;
    let spec = env.engine.spec("nier-2").unwrap();
    assert_eq!(spec.resume, Some(nier::engine::Resume { session: "session-nier-1".into(), fork: false }));
    assert_eq!(resume_markers(&env.events(t).await), 1);
}

#[tokio::test]
async fn a_clear_after_the_session_forbids_the_resume() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "remember 42").await;
    env.wait_events(t, 2).await;
    env.engine.set_session_read("session-nier-1", "claude-opus-5-5", 50_000, Some(nier::db::now_ms()));
    env.idle(t).await;
    env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "clear"}))).await;
    say(&env, t, "fresh").await;
    assert_eq!(env.engine.spec("nier-2").unwrap().resume, None);
}

#[tokio::test]
async fn a_failed_warm_write_at_start_leaves_no_registered_worker_and_the_next_message_starts_one() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    sqlx::query("CREATE TRIGGER no_warm BEFORE UPDATE ON workers WHEN NEW.state = 'warm' BEGIN SELECT RAISE(ABORT, 'no room'); END").execute(&env.state.pool).await.unwrap();
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hello"}))).await;
    assert_eq!(s, 200);
    env.settle(t).await;
    assert_eq!(env.state.workers.len(), 0);
    assert!(nier::db::workers::live_for_thread(&env.state.pool, t).await.unwrap().is_none());
    assert!(env.engine.live_names().await.is_empty());
    sqlx::query("DROP TRIGGER no_warm").execute(&env.state.pool).await.unwrap();
    say(&env, t, "again").await;
    assert_eq!(env.state.workers.len(), 1);
    let events = env.wait_events(t, 3).await;
    assert!(kinds(&events).contains(&"assistant_text:echo: again".to_string()), "{:?}", kinds(&events));
}

#[tokio::test]
async fn a_swap_whose_stopping_write_fails_keeps_the_worker_and_reports_the_write() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    sqlx::query("CREATE TRIGGER no_stopping BEFORE UPDATE ON workers WHEN NEW.state = 'stopping' BEGIN SELECT RAISE(ABORT, 'no room'); END").execute(&env.state.pool).await.unwrap();
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 0);
    assert_eq!(env.sink.count_of(BugKind::DbWriteFailed), 1);
    let running = env.state.workers.get(t).expect("the worker is kept");
    assert!(!running.read(|s| s.stopping));
    assert!(env.engine.live_names().await.contains(&"nier-1".to_string()));
    assert_eq!(nier::db::workers::live_for_thread(&env.state.pool, t).await.unwrap().unwrap().state, "warm");
}

fn worker_states(rx: &mut tokio::sync::broadcast::Receiver<nier::services::stream::StreamMsg>, thread: i64) -> Vec<String> {
    let mut out = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if let nier::services::stream::StreamMsg::Worker { thread_id, state } = m
            && thread_id == thread
        {
            out.push(state);
        }
    }
    out
}

#[tokio::test]
async fn a_swap_announces_the_end_of_the_worker_once() {
    let env = common::env_with(|c| c.idle_swap_secs = 0).await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    let mut rx = env.state.bus.subscribe();
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms() + 1000).await.swapped, 1);
    let states = worker_states(&mut rx, t);
    assert_eq!(states.last().map(String::as_str), Some("cold"));
    assert!(!states.contains(&"dead".to_string()), "{states:?}");
}

#[tokio::test]
async fn a_worker_found_gone_is_announced_dead_once() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    env.idle(t).await;
    let mut rx = env.state.bus.subscribe();
    env.engine.die("nier-1");
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms()).await.died, 1);
    assert_eq!(worker_states(&mut rx, t), vec!["dead"]);
}

#[tokio::test]
async fn a_registered_worker_found_gone_is_reported_whatever_its_row_says() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    sqlx::query("UPDATE workers SET state = 'starting'").execute(&env.state.pool).await.unwrap();
    env.engine.die("nier-1");
    assert_eq!(workers::sweep_once(&env.state, nier::db::now_ms()).await.died, 1);
    assert_eq!(env.sink.count_of(BugKind::WorkerDied), 1);
}

#[tokio::test]
async fn a_message_to_a_registered_worker_found_gone_reports_it_whatever_its_row_says() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    say(&env, t, "hi").await;
    env.wait_events(t, 2).await;
    sqlx::query("UPDATE workers SET state = 'starting'").execute(&env.state.pool).await.unwrap();
    env.engine.die("nier-1");
    say(&env, t, "again").await;
    assert_eq!(env.sink.count_of(BugKind::WorkerDied), 1);
}

#[tokio::test]
async fn a_missing_repos_folder_does_not_block_a_worker_start() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let c = &env.state.config;
    let _ = std::fs::remove_dir_all(&c.repos_dir);
    let doc = json!({"projects": {nier::util::winpath::forward(&c.topics_dir.to_string_lossy()): {"hasTrustDialogAccepted": true}, nier::util::winpath::forward(&c.scratch_dir.to_string_lossy()): {"hasTrustDialogAccepted": true}}});
    std::fs::write(&c.claude_json_path, doc.to_string()).unwrap();
    say(&env, t, "hi").await;
    env.settle(t).await;
    assert_eq!(env.sink.count_of(BugKind::WorkerStartBlocked), 0);
    assert!(!env.engine.names().is_empty());
}

#[tokio::test]
async fn an_untrusted_repos_folder_does_not_block_a_worker_start() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    let c = &env.state.config;
    std::fs::create_dir_all(&c.repos_dir).unwrap();
    let doc = json!({"projects": {nier::util::winpath::forward(&c.topics_dir.to_string_lossy()): {"hasTrustDialogAccepted": true}, nier::util::winpath::forward(&c.scratch_dir.to_string_lossy()): {"hasTrustDialogAccepted": true}}});
    std::fs::write(&c.claude_json_path, doc.to_string()).unwrap();
    say(&env, t, "hi").await;
    env.settle(t).await;
    let spec = env.engine.spec("nier-1").unwrap();
    let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&c.claude_json_path).unwrap()).unwrap();
    let trusted = doc["projects"][c.repos_dir.to_string_lossy().as_ref()]["hasTrustDialogAccepted"] == json!(true);
    assert_eq!(spec.extra_dirs.contains(&c.repos_dir), trusted);
    assert_eq!(env.sink.count_of(BugKind::ReposUntrusted), usize::from(!trusted));
    assert_eq!(env.sink.count_of(BugKind::WorkerStartBlocked), 0);
}

#[tokio::test]
async fn a_claude_code_worker_is_not_started_while_a_folder_is_untrusted() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    std::fs::create_dir_all(&env.state.config.repos_dir).unwrap();
    std::fs::write(&env.state.config.claude_json_path, r#"{"projects":{}}"#).unwrap();
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.settle(t).await;
    assert!(env.engine.names().is_empty());
    assert_eq!(env.sink.count_of(BugKind::WorkerStartBlocked), 1);
    let msg = env.sink.reports.lock().unwrap()[0].message.clone();
    assert!(msg.contains("nier migrate trust"), "{msg}");
    assert!(msg.contains(&env.state.config.topics_dir.to_string_lossy().into_owned()), "{msg}");
    assert!(!msg.contains(&env.state.config.repos_dir.to_string_lossy().into_owned()), "{msg}");
    assert_eq!(s, 200);
}

#[tokio::test]
async fn a_trust_refusal_does_not_start_cold_instead_of_resuming() {
    let env = common::env().await;
    let trusted = std::fs::read_to_string(&env.state.config.claude_json_path).unwrap();
    let t = env.new_thread("job").await;
    say(&env, t, "remember 42").await;
    env.wait_events(t, 2).await;
    env.engine.set_session_read("session-nier-1", "claude-opus-5-5", 50_000, Some(nier::db::now_ms()));
    env.engine.kill("nier-1").await.unwrap();
    std::fs::write(&env.state.config.claude_json_path, r#"{"projects":{}}"#).unwrap();
    say(&env, t, "still there").await;
    env.settle(t).await;
    assert!(!env.engine.names().contains(&"nier-2".to_string()));
    assert_eq!(env.sink.count_of(BugKind::WorkerStartBlocked), 1);
    std::fs::write(&env.state.config.claude_json_path, trusted).unwrap();
    say(&env, t, "again").await;
    assert_eq!(env.engine.spec("nier-2").unwrap().resume, Some(nier::engine::Resume { session: "session-nier-1".into(), fork: false }));
}

#[tokio::test]
async fn a_missing_claude_json_refuses_with_the_hint_and_a_bug() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    std::fs::remove_file(&env.state.config.claude_json_path).unwrap();
    say(&env, t, "hi").await;
    env.settle(t).await;
    assert!(env.engine.names().is_empty());
    assert_eq!(env.sink.count_of(BugKind::WorkerStartBlocked), 1);
    let msg = env.sink.reports.lock().unwrap()[0].message.clone();
    assert!(msg.contains("nier migrate trust"), "{msg}");
}

#[tokio::test]
async fn a_trusted_parent_covers_the_three_folders() {
    let env = common::env().await;
    let before = std::fs::read_to_string(&env.state.config.claude_json_path).unwrap();
    let t = env.new_thread("job").await;
    say(&env, t, "hello").await;
    env.wait_events(t, 2).await;
    assert_eq!(env.engine.names().len(), 1);
    assert_eq!(env.sink.count_of(BugKind::WorkerStartBlocked), 0);
    assert_eq!(std::fs::read_to_string(&env.state.config.claude_json_path).unwrap(), before);
}
