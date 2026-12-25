#![cfg(unix)]
mod common;
use nier::db::events::missing_echo;
use nier::engine::agy::{AgyConfig, AgyEngine};
use nier::engine::claude_code::tmux::FakeTmux;
use nier::engine::{Engine, EngineEvent, EngineEventKind};
use nier::services::conversation::{self, Append};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::net::unix::pipe;

const SESSION: &str = "51cc4f93-73ad-478c-a27e-a3fb56309777";
const FIXTURE: &str = include_str!("fixtures/agy-reattach-echo.jsonl");

fn turns() -> Vec<Vec<Value>> {
    let mut turns = vec![Vec::new()];
    for line in FIXTURE.lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        let ends = v.get("result").is_some();
        turns.last_mut().unwrap().push(v);
        if ends {
            turns.push(Vec::new());
        }
    }
    turns.pop();
    turns
}

fn append(path: &Path, v: &Value) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    writeln!(f, "{v}").unwrap();
}

fn serve(fifo: PathBuf, out: PathBuf, turn: Vec<Value>) {
    let receiver = pipe::OpenOptions::new().read_write(true).open_receiver(&fifo).unwrap();
    tokio::spawn(async move {
        let mut reader = tokio::io::BufReader::new(receiver).lines();
        if let Ok(Some(line)) = reader.next_line().await {
            let id = serde_json::from_str::<Value>(&line).unwrap()["id"].clone();
            for mut v in turn {
                if v.get("result").is_some() {
                    v["id"] = id.clone();
                }
                append(&out, &v);
            }
        }
    });
}

fn config(dir: &Path) -> AgyConfig {
    let mut c = AgyConfig::new("agy".into(), dir.to_path_buf(), "/nier bin/nier".into(), dir.join("sock"));
    c.poll = Duration::from_millis(20);
    c
}

async fn collect(rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) -> Vec<EngineEvent> {
    let mut out = Vec::new();
    loop {
        let e = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.expect("event in time").expect("channel open");
        let end = matches!(e.kind, EngineEventKind::TurnEnd);
        out.push(e);
        if end {
            return out;
        }
    }
}

async fn followed_all(dir: &Path, engine: &AgyEngine, handle: &nier::engine::WorkerHandle, rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>) {
    let size = std::fs::metadata(dir.join("7/out.jsonl")).unwrap().len();
    for _ in 0..200 {
        while let Ok(e) = rx.try_recv() {
            if let EngineEventKind::Followed { offset } = e.kind {
                engine.followed(handle, offset).await;
            }
        }
        if std::fs::read_to_string(dir.join("7/followed")).is_ok_and(|s| s.parse::<u64>().ok() == Some(size)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the tail never caught up");
}

async fn store(env: &common::Env, thread: i64, events: &[EngineEvent]) {
    for e in events {
        if let EngineEventKind::Usage { input, output, cache_read, cache_write, model, message_id } = &e.kind {
            let body = json!({"model": model, "input": input, "cache_write": cache_write, "cache_read": cache_read, "output": output, "message_id": message_id, "session_id": SESSION});
            let a = Append { thread_id: thread, kind: "usage", role: "assistant", body, internal: true, source_uuid: e.uuid.clone(), ts: None };
            conversation::append(&env.state, a).await.unwrap();
            continue;
        }
        let EngineEventKind::UserText { text } = &e.kind else { continue };
        let uuid = e.uuid.clone().unwrap();
        if conversation::claim_echo(&env.state, thread, text, &uuid).await.unwrap().is_none() {
            let a = Append { thread_id: thread, kind: "user_text", role: "user", body: json!({"text": text}), internal: false, source_uuid: Some(uuid), ts: None };
            conversation::append(&env.state, a).await.unwrap();
        }
    }
}

async fn typed(env: &common::Env, thread: i64, text: &str) -> i64 {
    let a = Append { thread_id: thread, kind: "user_text", role: "user", body: json!({"text": text}), internal: false, source_uuid: None, ts: Some(1) };
    conversation::append(&env.state, a).await.unwrap().unwrap().id
}

async fn row(env: &common::Env, id: i64) -> (Option<String>, Value) {
    let (uuid, body): (Option<String>, String) = sqlx::query_as("SELECT source_uuid, body_json FROM events WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap();
    (uuid, serde_json::from_str(&body).unwrap())
}

#[tokio::test]
async fn a_message_sent_after_a_reattach_is_echoed_and_claimed_and_a_replay_adds_nothing() {
    let env = common::env().await;
    let thread = env.new_thread("job").await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("7")).unwrap();
    let fifo = dir.path().join("7/in");
    assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let out = dir.path().join("7/out.jsonl");
    let turns = turns();
    let attach = || async {
        let tmux = Arc::new(FakeTmux::default());
        tmux.add_session("nier-agy-7");
        let engine = AgyEngine::new(tmux, config(dir.path()));
        let handle = engine.attach("nier-agy-7", &dir.path().join("cwd"), Some(SESSION)).await.unwrap();
        let rx = engine.events(&handle).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        (engine, handle, rx)
    };

    let a = typed(&env, thread, "message A").await;
    let (engine, handle, mut rx) = attach().await;
    serve(fifo.clone(), out.clone(), turns[0].clone());
    engine.send(&handle, "message A").await.unwrap();
    store(&env, thread, &collect(&mut rx).await).await;
    followed_all(dir.path(), &engine, &handle, &mut rx).await;
    engine.stop(&handle).await.unwrap();
    drop(rx);
    assert!(row(&env, a).await.0.is_some());

    let b = typed(&env, thread, "message B").await;
    let (engine, handle, mut rx) = attach().await;
    serve(fifo.clone(), out.clone(), turns[1].clone());
    engine.send(&handle, "message B").await.unwrap();
    store(&env, thread, &collect(&mut rx).await).await;
    let (uuid, body) = row(&env, b).await;
    assert!(uuid.is_some(), "B was never claimed");
    assert_eq!(body["read_by"], "echo");
    assert!(missing_echo(&env.state.pool, thread, i64::MAX).await.unwrap().is_empty());
    let (a_uuid, b_uuid) = (row(&env, a).await.0, uuid);
    assert_ne!(a_uuid, b_uuid);
    followed_all(dir.path(), &engine, &handle, &mut rx).await;
    engine.stop(&handle).await.unwrap();
    drop(rx);

    let count = |kind: &'static str| {
        let pool = env.state.pool.clone();
        async move { sqlx::query_scalar::<_, i64>("SELECT count(*) FROM events WHERE thread_id = ? AND kind = ?").bind(thread).bind(kind).fetch_one(&pool).await.unwrap() }
    };
    let before = (count("usage").await, count("user_text").await);
    assert_eq!(before, (2, 2));
    std::fs::write(dir.path().join("7/followed"), "0").unwrap();
    let (engine, handle, mut rx) = attach().await;
    let replay = tokio::time::timeout(Duration::from_secs(3), async {
        let mut all = Vec::new();
        while all.iter().filter(|e: &&EngineEvent| matches!(e.kind, EngineEventKind::TurnEnd)).count() < 2 {
            all.extend(collect(&mut rx).await);
        }
        all
    })
    .await
    .unwrap();
    store(&env, thread, &replay).await;
    assert_eq!((count("usage").await, count("user_text").await), before);
    engine.stop(&handle).await.unwrap();
}
