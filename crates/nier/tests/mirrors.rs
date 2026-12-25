#![cfg(unix)]
mod common;
use nier::db::transcripts as tq;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const T0: &str = "2026-11-20T10:00:00.000Z";
const T1: &str = "2026-11-21T10:00:00.000Z";
const DAY: i64 = 86_400_000;

struct Fx {
    env: common::Env,
    cwd: String,
    thread: i64,
}

fn pad() -> String {
    "x".repeat(700)
}

fn marker(source: &str, id: &str) -> String {
    format!("[This conversation was continued from {source} session {id}. Thinking was dropped.]\n\nthe first question {}", pad())
}

fn user(uuid: &str, ts: &str, cwd: &str, text: &str) -> Value {
    json!({"type": "user", "uuid": uuid, "timestamp": ts, "cwd": cwd, "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
}

fn assistant(uuid: &str, ts: &str, cwd: &str, text: &str) -> Value {
    json!({"type": "assistant", "uuid": uuid, "timestamp": ts, "cwd": cwd, "message": {"id": uuid, "role": "assistant", "content": [{"type": "text", "text": text}]}})
}

fn write(path: &Path, lines: &[Value]) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
    path.to_path_buf()
}

async fn fixture() -> Fx {
    let env = common::env().await;
    std::fs::write(&env.state.config.private_paths_file, "# private\n").unwrap();
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "alpha", "kind": "task"}))).await;
    assert_eq!(s, 200, "{t}");
    let id = t["id"].as_i64().unwrap();
    let cwd: String = sqlx::query_scalar("SELECT folder FROM topics WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap();
    Fx { env, cwd, thread: t["threads"][0]["id"].as_i64().unwrap() }
}

impl Fx {
    fn file(&self, session: &str) -> PathBuf {
        self.env.state.config.claude_projects_dir.join("-p").join(format!("{session}.jsonl"))
    }

    async fn scan(&self) -> Value {
        let (s, v) = self.env.call("POST", "/api/transcripts/scan", Some(json!({"dry_run": false}))).await;
        assert_eq!(s, 200, "{v}");
        v
    }

    async fn row(&self, session: &str) -> tq::TranscriptRow {
        tq::find(&self.env.state.pool, "claude-code", session, "").await.unwrap().unwrap()
    }

    async fn events(&self, id: i64) -> Vec<Value> {
        let (_, v) = self.env.call("GET", &format!("/api/transcripts/{id}/events?limit=500"), None).await;
        v.as_array().unwrap().clone()
    }

    fn seed(&self, id: &str) -> Vec<Value> {
        vec![user("s-u1", T0, &self.cwd, &marker("pi", id)), assistant("s-a1", T0, &self.cwd, &format!("the first answer {}", pad()))]
    }

    fn continued(&self, id: &str) -> Vec<Value> {
        let mut lines = self.seed(id);
        lines.push(user("s-u2", T1, &self.cwd, "a question added in claude"));
        lines.push(assistant("s-a2", T1, &self.cwd, "an answer added in claude"));
        lines
    }
}

#[tokio::test]
async fn a_pure_mirror_is_culled_as_mirror_without_importing_events() {
    let fx = fixture().await;
    write(&fx.file("m1"), &fx.seed("abc"));
    let report = fx.scan().await;
    assert_eq!(report["culled"]["mirror"], 1, "{report}");
    assert_eq!(report["imported_events"], 0);
    let row = fx.row("m1").await;
    assert_eq!((row.state.as_str(), row.cull_reason.as_deref(), row.topic_id), ("culled", Some("mirror"), None));
    assert!(fx.events(row.id).await.is_empty());
    assert!(tq::culled_at(&fx.env.state.pool, row.id).await.unwrap().is_some());
    let again = fx.scan().await;
    assert_eq!(again["culled"]["mirror"], 1);
}

#[tokio::test]
async fn the_agent_resume_mapping_marks_a_mirror_without_the_marker_text() {
    let fx = fixture().await;
    let path = write(&fx.file("m2"), &[user("p-u1", T0, &fx.cwd, &format!("plain question {}", pad())), assistant("p-a1", T0, &fx.cwd, &format!("plain answer {}", pad()))]);
    std::fs::write(&fx.env.state.config.mirrors_file, json!({path.to_string_lossy(): {"source": "/s.jsonl", "turns": 2, "at": 1}}).to_string()).unwrap();
    fx.scan().await;
    let row = fx.row("m2").await;
    assert_eq!((row.state.as_str(), row.cull_reason.as_deref()), ("culled", Some("mirror")));
}

#[tokio::test]
async fn a_continued_mirror_is_linked_and_only_the_turns_after_the_seed_are_imported() {
    let fx = fixture().await;
    write(&fx.file("m3"), &fx.continued("abc"));
    let report = fx.scan().await;
    assert_eq!(report["culled"]["mirror"], 0, "{report}");
    assert_eq!(report["imported_events"], 2);
    let row = fx.row("m3").await;
    assert_eq!((row.state.as_str(), row.thread_id), ("linked", Some(fx.thread)));
    assert_eq!(row.user_msgs, 1);
    let texts: Vec<String> = fx.events(row.id).await.iter().filter_map(|e| e["body"]["text"].as_str().map(str::to_string)).collect();
    assert_eq!(texts, ["a question added in claude", "an answer added in claude"]);
    assert_eq!(row.title.as_deref(), Some("a question added in claude"));
    fx.scan().await;
    assert_eq!(fx.events(row.id).await.len(), 2);
}

#[tokio::test]
async fn a_mirror_that_is_continued_later_leaves_the_culled_state() {
    let fx = fixture().await;
    let path = write(&fx.file("m4"), &fx.seed("abc"));
    fx.scan().await;
    assert_eq!(fx.row("m4").await.cull_reason.as_deref(), Some("mirror"));
    write(&path, &fx.continued("abc"));
    fx.scan().await;
    let row = fx.row("m4").await;
    assert_eq!((row.state.as_str(), row.cull_reason.as_deref()), ("linked", None));
    assert_eq!(fx.events(row.id).await.len(), 2);
}

async fn imported_as_plain_session(fx: &Fx, session: &str, lines: &[Value]) -> tq::TranscriptRow {
    let plain: Vec<Value> = lines.iter().enumerate().map(|(i, l)| if i == 0 { user("s-u1", T0, &fx.cwd, &format!("plain {}", pad())) } else { l.clone() }).collect();
    write(&fx.file(session), &plain);
    fx.scan().await;
    let row = fx.row(session).await;
    assert_eq!(row.state, "linked");
    assert_eq!(fx.events(row.id).await.len(), lines.len());
    row
}

async fn as_old_linked_mirror(fx: &Fx, row: &tq::TranscriptRow, session: &str, lines: &[Value]) {
    write(&fx.file(session), lines);
    sqlx::query("UPDATE transcripts SET bytes = 1 WHERE id = ?").bind(row.id).execute(&fx.env.state.pool).await.unwrap();
}

#[tokio::test]
async fn an_already_linked_pure_mirror_is_reclassified_its_events_deleted_and_the_change_recorded() {
    let fx = fixture().await;
    let lines = fx.seed("abc");
    let row = imported_as_plain_session(&fx, "m5", &lines).await;
    as_old_linked_mirror(&fx, &row, "m5", &lines).await;
    let report = fx.scan().await;
    assert_eq!(report["culled"]["mirror"], 1, "{report}");
    let now = fx.row("m5").await;
    assert_eq!((now.state.as_str(), now.cull_reason.as_deref(), now.topic_id, now.thread_id), ("culled", Some("mirror"), None, None));
    assert!(fx.events(row.id).await.is_empty());
    let (_, applied) = fx.env.call("GET", "/api/sort/applied", None).await;
    let list = applied.as_array().unwrap();
    assert!(list.iter().any(|a| a["action"] == "cull_session" && a["summary"].as_str().unwrap().contains("mirror")), "{applied}");
}

#[tokio::test]
async fn an_already_linked_continued_mirror_keeps_only_the_turns_after_the_seed() {
    let fx = fixture().await;
    let lines = fx.continued("abc");
    let row = imported_as_plain_session(&fx, "m6", &lines).await;
    as_old_linked_mirror(&fx, &row, "m6", &lines).await;
    fx.scan().await;
    let now = fx.row("m6").await;
    assert_eq!(now.state, "linked");
    let texts: Vec<String> = fx.events(row.id).await.iter().filter_map(|e| e["body"]["text"].as_str().map(str::to_string)).collect();
    assert_eq!(texts, ["a question added in claude", "an answer added in claude"]);
    let (_, applied) = fx.env.call("GET", "/api/sort/applied", None).await;
    assert!(applied.as_array().unwrap().iter().any(|a| a["action"] == "trim_mirror"), "{applied}");
    let id = applied.as_array().unwrap().iter().find(|a| a["action"] == "trim_mirror").unwrap()["id"].as_i64().unwrap();
    let (s, _) = fx.env.call("POST", &format!("/api/sort/applied/{id}/undo"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn culled_mirror_files_are_never_deleted_by_the_culled_cleanup() {
    let fx = fixture().await;
    let path = write(&fx.file("m7"), &fx.seed("abc"));
    fx.scan().await;
    let row = fx.row("m7").await;
    sqlx::query("UPDATE transcripts SET culled_at = ? WHERE id = ?").bind(nier::db::now_ms() - 90 * DAY).bind(row.id).execute(&fx.env.state.pool).await.unwrap();
    let (s, v) = fx.env.call("POST", "/api/upkeep/culled", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["sessions"], 0);
    assert!(path.exists());
    assert!(tq::culled_due(&fx.env.state.pool, nier::db::now_ms()).await.unwrap().is_empty());
}

#[test]
fn seed_end_is_the_first_message_with_a_later_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.jsonl");
    let head = [json!({"type": "session", "id": "x", "timestamp": T0}), json!({"type": "message", "timestamp": T0, "message": {"role": "user"}}), json!({"type": "message", "timestamp": T0, "message": {"role": "assistant"}})];
    write(&p, &head);
    assert_eq!(nier::services::transcripts::mirror_seed_end(&p, "pi").unwrap(), None);
    let size = std::fs::metadata(&p).unwrap().len();
    let mut more = head.to_vec();
    more.push(json!({"type": "message", "timestamp": T1, "message": {"role": "user"}}));
    write(&p, &more);
    assert_eq!(nier::services::transcripts::mirror_seed_end(&p, "pi").unwrap(), Some(size));
}
