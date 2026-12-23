mod common;
use nier::engine::claude_code::tmux::FakeTmux;
use nier::engine::claude_code::transcript::{Parser, project_dir};
use nier::engine::claude_code::{AdapterConfig, ClaudeCodeEngine};
use nier::engine::{Engine, EngineEvent, EngineEventKind};
use nier::services::stream::StreamMsg;
use nier::services::workers;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const SESSION: &str = "5e55";

fn transcript() -> Vec<Value> {
    let usage = |n: i64| json!({"input_tokens": n, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 10, "output_tokens": 7});
    vec![
        json!({"type": "attachment", "uuid": "s1", "attachment": {"type": "skill_listing", "content": "- burn: Sets up unattended work.\n- config: Change device config"}}),
        json!({"type": "user", "uuid": "u1", "message": {"content": "hi"}}),
        json!({"type": "assistant", "uuid": "a1", "message": {"id": "m1", "model": "opus", "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "sleep 99", "run_in_background": true}}], "usage": usage(5)}}),
        json!({"type": "user", "uuid": "r1", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "Command running in background with ID: b1. Output"}]}}),
        json!({"type": "assistant", "uuid": "a2", "message": {"id": "m2", "model": "opus", "stop_reason": "end_turn", "content": [{"type": "text", "text": "done"}], "usage": usage(6)}}),
        json!({"type": "system", "subtype": "turn_duration", "uuid": "d1"}),
        json!({"type": "user", "uuid": "u2", "message": {"content": "second"}}),
        json!({"type": "assistant", "uuid": "a3", "message": {"id": "m3", "model": "opus", "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "t2", "name": "TaskCreate", "input": {}}], "usage": usage(8)}}),
    ]
}

fn write_transcript(path: &Path, lines: &[Value]) -> Vec<u64> {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut text = String::new();
    let mut ends = Vec::new();
    for l in lines {
        text.push_str(&l.to_string());
        text.push('\n');
        ends.push(text.len() as u64);
    }
    std::fs::write(path, text).unwrap();
    ends
}

struct Rig {
    dir: tempfile::TempDir,
    cwd: PathBuf,
    path: PathBuf,
    workers: PathBuf,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("cwd");
    let path = project_dir(&dir.path().join("projects"), &cwd).join(format!("{SESSION}.jsonl"));
    let workers = dir.path().join("workers");
    std::fs::create_dir_all(workers.join("7")).unwrap();
    Rig { dir, cwd, path, workers }
}

impl Rig {
    fn engine(&self) -> ClaudeCodeEngine {
        let mut cfg = AdapterConfig::new("claude".into(), self.dir.path().join("projects"), self.workers.clone(), "/n".into(), self.dir.path().join("sock"));
        cfg.poll = Duration::from_millis(20);
        ClaudeCodeEngine::new(Arc::new(FakeTmux::default()), cfg)
    }

    fn saved(&self) -> Option<String> {
        std::fs::read_to_string(self.workers.join("7/followed")).ok()
    }
}

async fn until_caught_up(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> Vec<EngineEvent> {
    let mut out = Vec::new();
    loop {
        let e = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("event in time").expect("channel open");
        let done = e.kind == EngineEventKind::CaughtUp;
        out.push(e);
        if done {
            return out;
        }
    }
}

fn markers(events: &[EngineEvent]) -> Vec<(usize, EngineEventKind)> {
    events.iter().enumerate().filter(|(_, e)| matches!(e.kind, EngineEventKind::CatchUp { .. } | EngineEventKind::Followed { .. } | EngineEventKind::CaughtUp)).map(|(i, e)| (i, e.kind.clone())).collect()
}

fn uuids(events: &[EngineEvent]) -> Vec<&str> {
    events.iter().filter_map(|e| e.uuid.as_deref()).collect()
}

#[tokio::test]
async fn a_saved_position_restores_the_prefix_then_catches_up_the_rest() {
    let r = rig();
    let ends = write_transcript(&r.path, &transcript());
    let (saved, len) = (ends[4], *ends.last().unwrap());
    std::fs::write(r.workers.join("7/followed"), format!("{SESSION} {saved}")).unwrap();
    let engine = r.engine();
    let handle = engine.attach_from("nier-7", &r.cwd, Some(SESSION), Some("a3")).await.unwrap();
    let mut rx = engine.events(&handle).await.unwrap();
    let events = until_caught_up(&mut rx).await;

    let marks = markers(&events);
    assert_eq!(marks[0], (0, EngineEventKind::CatchUp { restore_until: saved, until: len }));
    let restore_end = marks.iter().find(|(_, k)| *k == EngineEventKind::Followed { offset: saved }).expect("a marker at the end of the restored part").0;
    assert_eq!(marks.last().unwrap().1, EngineEventKind::CaughtUp);
    assert_eq!(marks[marks.len() - 2].1, EngineEventKind::Followed { offset: len });
    let before: Vec<&str> = uuids(&events[..restore_end]);
    let after: Vec<&str> = uuids(&events[restore_end..]);
    assert!(before.contains(&"u1") && before.contains(&"a2") && !before.contains(&"u2"), "{before:?}");
    assert!(after.contains(&"u2") && after.iter().any(|u| u.starts_with("a3")) && !after.contains(&"a2"), "{after:?}");
    assert_eq!(r.saved().as_deref(), Some(format!("{SESSION} {saved}").as_str()), "the engine saves nothing until the pump says the events are stored");
}

#[tokio::test]
async fn the_position_is_saved_only_when_the_pump_acknowledges_and_only_forward() {
    let r = rig();
    let ends = write_transcript(&r.path, &transcript());
    let engine = r.engine();
    let handle = engine.attach("nier-7", &r.cwd, Some(SESSION)).await.unwrap();
    let mut rx = engine.events(&handle).await.unwrap();
    let events = until_caught_up(&mut rx).await;
    assert!(events.iter().any(|e| e.kind == EngineEventKind::Followed { offset: *ends.last().unwrap() }));
    assert_eq!(r.saved(), None);
    engine.followed(&handle, ends[3]).await;
    assert!(!r.workers.join("7/followed.tmp").exists(), "the file is replaced in one rename");
    assert_eq!(r.saved().as_deref(), Some(format!("{SESSION} {}", ends[3]).as_str()));
    engine.followed(&handle, ends[1]).await;
    assert_eq!(r.saved().as_deref(), Some(format!("{SESSION} {}", ends[3]).as_str()), "never backwards");
    engine.followed(&handle, ends[6]).await;
    assert_eq!(r.saved().as_deref(), Some(format!("{SESSION} {}", ends[6]).as_str()));
}

#[tokio::test]
async fn a_restart_between_two_markers_resumes_at_the_last_acknowledged_offset() {
    let r = rig();
    let ends = write_transcript(&r.path, &transcript());
    let engine = r.engine();
    let handle = engine.attach("nier-7", &r.cwd, Some(SESSION)).await.unwrap();
    let mut rx = engine.events(&handle).await.unwrap();
    let first = until_caught_up(&mut rx).await;
    let acknowledged = ends[5];
    assert!(first.iter().any(|e| e.kind == EngineEventKind::Followed { offset: *ends.last().unwrap() }));
    engine.followed(&handle, acknowledged).await;
    engine.stop(&handle).await.unwrap();
    drop(rx);

    let engine = r.engine();
    let handle = engine.attach("nier-7", &r.cwd, Some(SESSION)).await.unwrap();
    let mut rx = engine.events(&handle).await.unwrap();
    let second = until_caught_up(&mut rx).await;
    assert_eq!(second[0].kind, EngineEventKind::CatchUp { restore_until: acknowledged, until: *ends.last().unwrap() });
    let restore_end = markers(&second).iter().find(|(_, k)| *k == EngineEventKind::Followed { offset: acknowledged }).unwrap().0;
    let replayed: Vec<&str> = uuids(&second[restore_end..]);
    assert_eq!(replayed.iter().filter(|u| **u == "u2").count(), 1);
    assert!(!replayed.contains(&"a2") && !replayed.contains(&"u1"), "{replayed:?}");
}

#[tokio::test]
async fn without_a_saved_position_it_starts_at_the_line_of_the_last_stored_event() {
    let r = rig();
    let ends = write_transcript(&r.path, &transcript());
    for (stored, from) in [("a2", ends[3]), ("u2", ends[5]), ("a3", ends[6])] {
        let engine = r.engine();
        let handle = engine.attach_from("nier-7", &r.cwd, Some(SESSION), Some(stored)).await.unwrap();
        let mut rx = engine.events(&handle).await.unwrap();
        let events = until_caught_up(&mut rx).await;
        assert_eq!(events[0].kind, EngineEventKind::CatchUp { restore_until: from, until: *ends.last().unwrap() }, "last stored {stored}");
        engine.stop(&handle).await.unwrap();
    }
}

#[tokio::test]
async fn a_position_that_cannot_be_trusted_falls_back_to_the_stored_event_or_the_start() {
    let r = rig();
    let ends = write_transcript(&r.path, &transcript());
    let len = *ends.last().unwrap();
    let from = |stored: Option<&'static str>, saved: Option<String>| {
        let (r, saved) = (&r, saved.clone());
        async move {
            match saved {
                Some(s) => std::fs::write(r.workers.join("7/followed"), s).unwrap(),
                None => drop(std::fs::remove_file(r.workers.join("7/followed"))),
            }
            let engine = r.engine();
            let handle = engine.attach_from("nier-7", &r.cwd, Some(SESSION), stored).await.unwrap();
            let mut rx = engine.events(&handle).await.unwrap();
            let first = rx.recv().await.unwrap();
            engine.stop(&handle).await.unwrap();
            first.kind
        }
    };
    let at = |restore_until| EngineEventKind::CatchUp { restore_until, until: len };
    assert_eq!(from(None, None).await, at(0), "nothing stored, nothing saved");
    assert_eq!(from(Some("not-in-the-file"), None).await, at(0), "the stored event is not in this transcript");
    assert_eq!(from(Some("a2"), Some(format!("other-session {}", ends[5]))).await, at(ends[3]), "another session's position is ignored");
    assert_eq!(from(Some("a2"), Some(format!("{SESSION} {}", len + 1))).await, at(ends[3]), "a position beyond the file is ignored");
    assert_eq!(from(Some("a2"), Some("garbage".into())).await, at(ends[3]), "an unreadable position file is ignored");
    assert_eq!(from(Some("a2"), Some(format!("{SESSION} {}", ends[5]))).await, at(ends[5]), "the saved position wins over the stored event");
}

#[tokio::test]
async fn restoring_a_sixteen_megabyte_transcript_is_only_cpu_work() {
    let filler = "x".repeat(2400);
    let mut lines = Vec::new();
    for i in 0..6500 {
        lines.push(if i % 2 == 0 {
            json!({"type": "assistant", "uuid": format!("a{i}"), "message": {"id": format!("m{i}"), "model": "opus", "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": format!("t{i}"), "name": "Read", "input": {"file_path": filler}}], "usage": {"input_tokens": 1, "output_tokens": 1}}})
        } else {
            json!({"type": "user", "uuid": format!("r{i}"), "message": {"content": [{"type": "tool_result", "tool_use_id": format!("t{}", i - 1), "content": filler}]}})
        });
    }
    let r = rig();
    write_transcript(&r.path, &lines);
    let size = std::fs::metadata(&r.path).unwrap().len();
    assert!(size > 15 << 20, "{size}");
    let started = std::time::Instant::now();
    let mut parser = Parser::new();
    let mut events = 0;
    for line in std::fs::read_to_string(&r.path).unwrap().lines() {
        events += parser.parse_line(line).len();
    }
    let took = started.elapsed();
    eprintln!("parsed {events} events of {size} bytes in {took:?}");
    assert!(took < Duration::from_secs(if cfg!(debug_assertions) { 30 } else { 3 }), "{took:?}");
}

struct Pump {
    env: common::Env,
    fresh: nier::AppState,
    thread: i64,
    name: String,
    bus: tokio::sync::broadcast::Receiver<StreamMsg>,
}

async fn restarted_worker() -> Pump {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "boot"}))).await;
    env.wait_events(thread, 2).await;
    env.settle(thread).await;
    let name = env.engine.names()[0].clone();
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    let bus = fresh.bus.subscribe();
    Pump { env, fresh, thread, name, bus }
}

impl Pump {
    fn push(&self, kind: EngineEventKind) {
        self.env.engine.push(&self.name, kind);
    }

    fn running(&self) -> Arc<workers::Running> {
        self.fresh.workers.get(self.thread).unwrap()
    }

    async fn rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM events WHERE thread_id = ?").bind(self.thread).fetch_one(&self.env.state.pool).await.unwrap()
    }

    fn drain_bus(&mut self) -> Vec<&'static str> {
        let mut names = Vec::new();
        while let Ok(m) = self.bus.try_recv() {
            names.push(m.name());
        }
        names
    }
}

fn replayed_turn() -> Vec<EngineEventKind> {
    let usage = |id: &str| EngineEventKind::Usage { model: "opus".into(), input: 5, cache_write: 0, cache_read: 10, output: 7, message_id: id.into() };
    vec![
        EngineEventKind::Skills { list: vec![("burn".into(), "Sets up unattended work.".into())] },
        EngineEventKind::UserText { text: "hi".into() },
        EngineEventKind::ToolCall { id: "t1".into(), name: "Bash".into(), input: json!({"command": "sleep 99", "run_in_background": true}) },
        usage("m1"),
        EngineEventKind::ToolResult { tool_use_id: "t1".into(), content: "Command running in background with ID: b1. Output".into(), is_error: false },
        EngineEventKind::AssistantText { text: "done".into(), message_id: Some("m2".into()), stop_reason: Some("end_turn".into()) },
        usage("m2"),
        EngineEventKind::TurnEnd,
        EngineEventKind::UserText { text: "second".into() },
        EngineEventKind::ToolCall { id: "t2".into(), name: "TaskCreate".into(), input: json!({}) },
        EngineEventKind::ToolCall { id: "t3".into(), name: "Bash".into(), input: json!({"command": "ls"}) },
    ]
}

#[derive(Debug, PartialEq)]
struct Shape {
    working: bool,
    turn_open: bool,
    open_tools: Vec<String>,
    fg_bash: Vec<String>,
    expect_bg: Vec<String>,
    task_calls: Vec<String>,
    bg_shells: Vec<(String, String, bool)>,
    context_tokens: i64,
    last_model: Option<String>,
    skills: Vec<(String, String)>,
    lines_seen: u64,
    lines_at_turn_end: u64,
}

fn shape(r: &workers::Running) -> Shape {
    let s = r.status_for_tests();
    let sorted = |it: Vec<String>| {
        let mut v = it;
        v.sort();
        v
    };
    Shape {
        working: s.working,
        turn_open: s.turn_open,
        open_tools: sorted(s.open_tools.iter().cloned().collect()),
        fg_bash: sorted(s.fg_bash.keys().cloned().collect()),
        expect_bg: sorted(s.expect_bg.iter().cloned().collect()),
        task_calls: sorted(s.task_calls.iter().cloned().collect()),
        bg_shells: s.bg_shells.iter().map(|b| (b.id.clone(), b.command.clone(), b.ended.is_some())).collect(),
        context_tokens: s.context_tokens,
        last_model: s.last_model.clone(),
        skills: s.skills.clone(),
        lines_seen: s.lines_seen,
        lines_at_turn_end: s.lines_at_turn_end,
    }
}

async fn wait_for_events_handled(p: &Pump, until: impl Fn(&workers::Running) -> bool) {
    let running = p.running();
    common::wait_for("the pump handling the pushed events", async || until(&running)).await;
}

#[tokio::test]
async fn a_restored_prefix_rebuilds_the_state_of_a_full_replay_and_writes_nothing() {
    let events = replayed_turn();

    let full = restarted_worker().await;
    let rows_before = full.rows().await;
    for kind in events.clone() {
        full.push(kind);
    }
    wait_for_events_handled(&full, |r| r.status_for_tests().lines_seen >= 7).await;
    common::wait_for("the events stored", async || full.rows().await >= rows_before + 6).await;
    assert!(full.rows().await > rows_before);
    let expected = shape(&full.running());
    assert_eq!(expected.bg_shells, vec![("b1".to_string(), "sleep 99".to_string(), false)]);
    assert_eq!(expected.task_calls, vec!["t2".to_string()]);
    assert_eq!(expected.skills.len(), 1);

    let mut resumed = restarted_worker().await;
    let rows_before = resumed.rows().await;
    resumed.drain_bus();
    resumed.push(EngineEventKind::CatchUp { restore_until: 100, until: 100 });
    for kind in events {
        resumed.push(kind);
    }
    resumed.push(EngineEventKind::Followed { offset: 100 });
    common::wait_for("the restore to end", async || resumed.running().read(|s| s.catch_up.as_ref().is_some_and(|c| c.offset == 100))).await;
    assert!(resumed.running().read(|s| s.catching_up() && !s.restoring()));
    assert_eq!(shape(&resumed.running()), expected);
    assert_eq!(resumed.rows().await, rows_before, "restoring writes no event");
    assert_eq!(resumed.drain_bus(), vec!["activity"], "restoring sends only the catching-up line");
    assert_eq!(resumed.env.engine.saved_positions(&resumed.name), Vec::<u64>::new(), "nothing is saved while restoring");
}

#[tokio::test]
async fn the_caught_up_part_is_stored_and_acknowledged_in_order_and_ends_with_one_state_message() {
    let mut p = restarted_worker().await;
    let rows_before = p.rows().await;
    p.drain_bus();
    p.push(EngineEventKind::CatchUp { restore_until: 10, until: 30 });
    p.push(EngineEventKind::UserText { text: "old".into() });
    p.push(EngineEventKind::Followed { offset: 10 });
    p.push(EngineEventKind::AssistantText { text: "while nier was away".into(), message_id: Some("m9".into()), stop_reason: Some("end_turn".into()) });
    p.push(EngineEventKind::TurnEnd);
    p.push(EngineEventKind::Followed { offset: 30 });
    common::wait_for("the second marker acknowledged", async || p.env.engine.saved_positions(&p.name) == vec![30]).await;
    assert_eq!(p.rows().await, rows_before + 1, "the position 30 is acknowledged after the stored event");
    assert!(p.running().read(|s| s.catching_up()));
    let during = p.drain_bus();
    assert!(!during.contains(&"worker") && during.iter().filter(|n| **n == "activity").count() <= 1, "{during:?}");

    p.push(EngineEventKind::CaughtUp);
    common::wait_for("the end of the catch-up", async || !p.running().read(|s| s.catching_up())).await;
    let mut after = Vec::new();
    common::wait_for("the state and the activity sent once", async || {
        after.extend(p.drain_bus());
        after.contains(&"worker") && after.contains(&"activity")
    })
    .await;
    assert_eq!(after.iter().filter(|n| **n == "worker").count(), 1, "{after:?}");
}

#[tokio::test]
async fn the_database_gives_the_last_stored_line_uuid_of_a_thread() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    assert_eq!(nier::db::workers::last_transcript_uuid(&env.state.pool, thread).await.unwrap(), None);
    for (kind, uuid) in [("user_text", "u1"), ("tool_call", "a1:tool:t1"), ("tool_result", "r1:result:t1"), ("usage", "usage:m1")] {
        sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal, source_uuid) VALUES (?, (SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE thread_id = ?), 1, ?, 'x', '{}', 0, ?)")
            .bind(thread)
            .bind(thread)
            .bind(kind)
            .bind(uuid)
            .execute(&env.state.pool)
            .await
            .unwrap();
    }
    assert_eq!(nier::db::workers::last_transcript_uuid(&env.state.pool, thread).await.unwrap().as_deref(), Some("r1"));
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, internal, source_uuid) VALUES (?, 99, 1, 'user_text', 'user', '{}', 0, 'u9#2')").bind(thread).execute(&env.state.pool).await.unwrap();
    assert_eq!(nier::db::workers::last_transcript_uuid(&env.state.pool, thread).await.unwrap().as_deref(), Some("u9"), "a claimed part of a joined echo points to its line");
}

#[tokio::test]
async fn one_worker_that_cannot_be_re_attached_is_reported_and_the_others_are_still_attached() {
    let env = common::env().await;
    let mut threads = Vec::new();
    for name in ["one", "two", "three"] {
        let thread = env.new_thread(name).await;
        env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "boot"}))).await;
        env.wait_events(thread, 2).await;
        threads.push(thread);
    }
    let broken: i64 = sqlx::query_scalar("SELECT id FROM workers WHERE thread_id = ?").bind(threads[1]).fetch_one(&env.state.pool).await.unwrap();
    env.engine.fail_attach(&format!("nier-{broken}"));
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    assert!(fresh.workers.get(threads[0]).is_some() && fresh.workers.get(threads[2]).is_some());
    assert!(fresh.workers.get(threads[1]).is_none());
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::WorkerAttachFailed), 1);
}

async fn next_activity(p: &mut Pump) -> nier::services::model::activity::ActivityView {
    for _ in 0..400 {
        while let Ok(m) = p.bus.try_recv() {
            if let StreamMsg::Activity(view) = m {
                return view;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no activity message");
}

#[tokio::test]
async fn the_thread_shows_catching_up_with_the_bytes_read_and_loses_it_at_the_end() {
    let mut p = restarted_worker().await;
    p.drain_bus();
    p.push(EngineEventKind::CatchUp { restore_until: 10, until: 110 });
    let view = next_activity(&mut p).await;
    assert_eq!((view.running, view.verb.as_str()), (true, "Catching up"));
    assert_eq!(view.catch_up, Some(nier::services::model::activity::CatchUpProgress { done: 0, total: 100 }));
    let got = nier::services::activity::get(&p.fresh, p.thread).await.unwrap().expect("the activity route shows the catch-up");
    assert_eq!(got.catch_up, view.catch_up);

    tokio::time::sleep(Duration::from_millis(1100)).await;
    p.push(EngineEventKind::Followed { offset: 60 });
    let view = next_activity(&mut p).await;
    assert_eq!(view.catch_up, Some(nier::services::model::activity::CatchUpProgress { done: 50, total: 100 }));

    p.push(EngineEventKind::CaughtUp);
    let view = next_activity(&mut p).await;
    assert_eq!((view.running, view.catch_up), (false, None));
    assert!(nier::services::activity::get(&p.fresh, p.thread).await.unwrap().is_none());
}
