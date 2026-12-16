mod common;
use nier::cli::uclient::{InternalCaller, SocketCaller};
use nier::services::workers::token_hash;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

const TOKEN: &str = "tok-forms";

const KINDS: [&str; 11] = [
    "permission-bash",
    "permission-edit",
    "permission-write",
    "permission-webfetch",
    "permission-mcp",
    "question-single",
    "question-multi",
    "question-tabs",
    "question-other",
    "question-button",
    "plan-approval",
];

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/forms")
}

fn load(name: &str) -> Value {
    let path = fixtures_dir().join(format!("{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap()
}

struct Rig {
    env: common::Env,
    socket: PathBuf,
    topic: i64,
    thread: i64,
}

async fn rig() -> Rig {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "forms", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let topic = t["id"].as_i64().unwrap();
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (77, ?, 'fake', 'nier-77', ?, 'warm', 1, 1)")
        .bind(thread)
        .bind(token_hash(TOKEN))
        .execute(&env.state.pool)
        .await
        .unwrap();
    let socket = env.state.config.socket_path.clone();
    let state = env.state.clone();
    let path = socket.clone();
    tokio::spawn(async move { nier::internal::serve_at(state, &path).await.unwrap() });
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Rig { env, socket, topic, thread }
}

async fn open_item(rig: &Rig) -> Value {
    for _ in 0..300 {
        let (_, list) = rig.env.call("GET", &format!("/api/items?topic={}", rig.topic), None).await;
        if let Some(item) = list.as_array().unwrap().iter().find(|i| i["blocking"] == true && i["state"] == "open") {
            return item.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no open blocking item appeared");
}

fn hook_payload(name: &str, recorded: &Value) -> Value {
    if name.starts_with("question-") && name != "question-button" {
        return json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": recorded["questions"]}, "session_id": recorded["session_id"]});
    }
    recorded.clone()
}

fn assert_choices_match(name: &str, recorded: &Value, live: &Value) {
    let (recorded, live) = (recorded.as_array().unwrap(), live.as_array().unwrap());
    assert_eq!(recorded.len(), live.len(), "{name}: number of choices");
    for (r, l) in recorded.iter().zip(live) {
        assert_eq!(r["id"], l["id"], "{name}: choice id");
        let (r, l) = (r["label"].as_str().unwrap(), l["label"].as_str().unwrap());
        match r.strip_suffix("...") {
            Some(head) => assert!(l.starts_with(head), "{name}: label {l:?} does not start with {head:?}"),
            None => assert_eq!(l, r, "{name}: choice label"),
        }
    }
}

fn assert_item_matches(name: &str, recorded: &Value, live: &Value) {
    assert_choices_match(name, &recorded["choices"], &live["choices"]);
    for key in ["kind", "text", "short", "blocking", "allow_other", "cmd", "questions"] {
        assert_eq!(&live[key], &recorded[key], "{name}: item field {key}");
    }
    if !recorded["tool"].is_null() {
        assert_eq!(live["tool"], recorded["tool"], "{name}: item field tool");
    }
}

async fn replay(name: &str) {
    replay_with(name, None, None).await;
}

async fn replay_with(name: &str, answer: Option<Value>, decision: Option<Value>) {
    let mut fx = load(name);
    if let Some(a) = answer {
        fx["answer"] = a;
    }
    if let Some(d) = decision {
        fx["decision"] = d;
    }
    let rig = rig().await;
    let caller = SocketCaller { socket: rig.socket.clone(), token: TOKEN.into() };
    let button = name == "question-button";
    let hold = if button {
        let text = fx["hook_payload"]["text"].as_str().unwrap().to_string();
        let (s, v) = caller.call("POST", "/internal/button", Some(json!({"verb": "question", "text": text}))).await.unwrap();
        assert_eq!(s, 200, "{name}: {v}");
        None
    } else {
        let payload = hook_payload(name, &fx["hook_payload"]);
        let held = tokio::spawn(async move { caller.call("POST", "/internal/permission", Some(payload)).await.unwrap() });
        Some(held)
    };
    let item = open_item(&rig).await;
    assert_item_matches(name, &fx["item"], &item);
    let id = item["id"].as_i64().unwrap();
    let (s, v) = rig.env.call("POST", &format!("/api/items/{id}/answer"), Some(fx["answer"].clone())).await;
    assert_eq!(s, 200, "{name}: {v}");
    assert_eq!(v["state"], "closed", "{name}");
    match hold {
        Some(held) => {
            let (status, decision) = held.await.unwrap();
            assert_eq!(status, 200, "{name}");
            assert_eq!(decision, fx["decision"], "{name}: the hook got another decision than the one Claude Code accepted");
        }
        None => {
            let pending_id: i64 = sqlx::query_scalar("SELECT id FROM pending ORDER BY id DESC LIMIT 1").fetch_one(&rig.env.state.pool).await.unwrap();
            let expected = fx["decision"]["paste"].as_str().unwrap().replace("#<id>", &format!("#{pending_id}"));
            let events = rig.env.wait_events(rig.thread, 2).await;
            assert!(events.iter().any(|e| e["kind"] == "user_text" && e["body"]["text"] == expected.as_str()), "{name}: expected the person's message {expected:?} in {events:?}");
        }
    }
}

macro_rules! recorded {
    ($($test:ident => $name:expr),+ $(,)?) => {
        $(#[tokio::test] async fn $test() { replay($name).await; })+
    };
}

recorded! {
    permission_bash => "permission-bash",
    permission_edit => "permission-edit",
    permission_write => "permission-write",
    permission_webfetch => "permission-webfetch",
    permission_mcp => "permission-mcp",
    question_single => "question-single",
    question_multi => "question-multi",
    question_tabs => "question-tabs",
    question_other => "question-other",
    question_button => "question-button",
    plan_approval => "plan-approval",
}

#[tokio::test]
async fn plan_manual_approval_allows() {
    replay_with("plan-approval", Some(json!({"choice": "manual"})), Some(json!({"allow": true}))).await;
}

#[tokio::test]
async fn plan_keep_planning_denies_with_the_typed_feedback() {
    replay_with("plan-approval", Some(json!({"choice": "keep_planning", "note": "use python"})), Some(json!({"allow": false, "message": "use python"}))).await;
}

#[tokio::test]
async fn plan_keep_planning_without_feedback_says_to_keep_planning() {
    replay_with("plan-approval", Some(json!({"choice": "keep_planning"})), Some(json!({"allow": false, "message": nier::services::form_view::PLAN_KEEP_PLANNING}))).await;
}

#[tokio::test]
async fn plan_old_allow_still_works() {
    replay_with("plan-approval", Some(json!({"choice": "allow"})), None).await;
}

#[test]
fn every_fixture_has_a_test_and_one_claude_code_version() {
    let mut on_disk: Vec<String> = std::fs::read_dir(fixtures_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .map(|e| e.path().file_stem().unwrap().to_string_lossy().into_owned())
        .filter(|n| n != "keys" && n != "interrupt")
        .collect();
    on_disk.sort();
    let mut expected: Vec<String> = KINDS.iter().map(|s| s.to_string()).collect();
    expected.sort();
    assert_eq!(on_disk, expected);
    let keys = load("keys");
    let version = keys["claude_version"].as_str().unwrap();
    for name in KINDS {
        assert_eq!(load(name)["claude_version"], version, "{name} was recorded on another Claude Code version than keys.json");
    }
    assert_eq!(load("interrupt")["claude_version"], version);
}

#[test]
fn fixtures_hold_nothing_private() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(fixtures_dir()).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.extend(std::fs::read_dir(fixtures_dir().join("tui")).unwrap().filter_map(|e| e.ok()).map(|e| e.path()));
    for path in files.into_iter().filter(|p| p.is_file()) {
        let text = std::fs::read_to_string(&path).unwrap();
        for needle in [format!("/home/{}", "rom"), format!("{}-test", "nier"), "@".to_string()] {
            assert!(!text.contains(needle.as_str()), "{} holds {needle}", path.display());
        }
    }
}
