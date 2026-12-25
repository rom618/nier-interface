mod common;
use nier::db::workers as workers_q;
use nier::services::conversation::{self, Append};
use nier::services::{buttons, sort};
use serde_json::{Value, json};

fn row(session: &str, cwd: Option<&str>, state: &str, topic: Option<(i64, i64)>, started: i64, first_user: &str) -> nier::db::transcripts::NewTranscript {
    nier::db::transcripts::NewTranscript { engine: "claude-code".into(), session_id: session.into(), agent_id: String::new(), parent_id: None, path: String::new(), start_cwd: cwd.map(str::to_string), origin: "terminal".into(), state: state.into(), cull_reason: None, topic_id: topic.map(|t| t.0), thread_id: topic.map(|t| t.1), started, ended: None, title: None, user_msgs: 3, bytes: 5000, first_user: Some(first_user.into()), scanned: 1 }
}

async fn fixture() -> common::Env {
    let env = common::env().await;
    let issues = env.state.config.legacy_issues_dir.clone().unwrap();
    for name in ["alpha", "beta", "gamma", "dotfiles"] {
        std::fs::create_dir_all(issues.join(name)).unwrap();
    }
    std::fs::write(issues.join("alpha/README.md"), "# Alpha\nbuilds the widget").unwrap();
    std::fs::write(issues.join("beta/HANDOFF.md"), "next: ship beta").unwrap();
    let docs = env.state.config.docs_repos[0].clone();
    std::fs::create_dir_all(docs.join("topics")).unwrap();
    std::fs::write(docs.join("topics/beta-page.md"), format!("---\nname: beta-page\nsummary: the beta story\nfolder: {}\n---\n# Beta\n", issues.join("beta").display())).unwrap();
    nier::services::migrate::import_folders(&env.state).await.unwrap();
    let alpha = nier::db::topics::get_topic_by_name(&env.state.pool, "alpha").await.unwrap().unwrap();
    let thread = nier::db::transcripts::first_thread(&env.state.pool, alpha.id).await.unwrap().unwrap();
    nier::db::transcripts::upsert(&env.state.pool, &row("s1", Some(issues.join("alpha").to_string_lossy().as_ref()), "linked", Some((alpha.id, thread)), 10, r#"["please build the widget","and test it"]"#)).await.unwrap();
    env
}

async fn press(env: &common::Env, run_topic_thread: i64, folder: &str, action: &str, target: Option<&str>, reason: &str) -> Result<Value, nier::error::ServiceError> {
    let worker = workers_q::live_for_thread(&env.state.pool, run_topic_thread).await.unwrap().unwrap();
    let mut data = json!({"folder": folder, "action": action});
    if let Some(t) = target {
        data["target"] = json!(t);
    }
    buttons::press(&env.state, &worker, "propose-sort", reason, Some(data)).await
}

async fn start(env: &common::Env) -> (i64, i64) {
    let (s, run) = env.call("POST", "/api/sort/propose", None).await;
    assert_eq!(s, 200, "{run}");
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let scratch = topics.as_array().unwrap().iter().find(|t| t["id"] == run["topic_id"]).unwrap().clone();
    let thread = scratch["threads"][0]["id"].as_i64().unwrap();
    env.settle(thread).await;
    (run["id"].as_i64().unwrap(), thread)
}

fn topic_id(topics: &Value, name: &str) -> i64 {
    topics.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["id"].as_i64().unwrap()
}

#[tokio::test]
async fn propose_builds_inputs_and_starts_one_opus_worker_in_a_scratch_topic() {
    let env = fixture().await;
    let (run, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let scratch = topics.as_array().unwrap().iter().find(|t| t["name"].as_str().unwrap().starts_with("sort-")).unwrap();
    let folder = nier::services::topic_files::scratch_dir(&env.state.config, scratch["id"].as_i64().unwrap());
    let index: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("tmp/inputs/index.json")).unwrap()).unwrap();
    let names: Vec<_> = index.as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["alpha", "beta", "dotfiles", "gamma"]);
    let alpha: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("tmp/inputs/alpha.json")).unwrap()).unwrap();
    assert!(alpha["readme"].as_str().unwrap().contains("builds the widget"));
    assert_eq!(alpha["first_user_messages"], json!(["please build the widget"]));
    let beta: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("tmp/inputs/beta.json")).unwrap()).unwrap();
    assert_eq!(beta["handoff"], "next: ship beta");
    assert_eq!(beta["topic_pages"][0]["summary"], "the beta story");
    assert_eq!(env.engine.names().len(), 1);
    let spec = env.engine.spec("nier-1").unwrap();
    assert_eq!(spec.model, "opus");
    let sent = env.engine.sent("nier-1");
    assert!(sent[1].contains("propose-sort") && sent[1].contains("4 folders"));
    let (s, _) = env.call("POST", "/api/sort/propose", None).await;
    assert_eq!(s, 409);
    let _ = (run, thread);
}

#[tokio::test]
async fn proposals_are_recorded_validated_listed_and_the_run_ends_with_done() {
    let env = fixture().await;
    let (run, thread) = start(&env).await;
    press(&env, thread, "dotfiles", "area", None, "recurring").await.unwrap();
    press(&env, thread, "beta", "thread_of", Some("dotfiles"), "belongs to dotfiles").await.unwrap();
    press(&env, thread, "beta", "thread_of", Some("dotfiles"), "belongs, said twice").await.unwrap();
    assert!(press(&env, thread, "nope", "task", None, "x").await.is_err());
    assert!(press(&env, thread, "gamma", "merge_into", None, "x").await.is_err());
    assert!(press(&env, thread, "gamma", "explode", None, "x").await.is_err());
    let (_, list) = env.call("GET", "/api/sort/proposals?state=pending", None).await;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let beta = list.iter().find(|p| p["topic"] == "beta").unwrap();
    assert_eq!((beta["action"].as_str(), beta["target"].as_str(), beta["reason"].as_str()), (Some("thread_of"), Some("dotfiles"), Some("belongs, said twice")));
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    buttons::press(&env.state, &worker, "done", "all sorted", None).await.unwrap();
    let (_, runs) = env.call("GET", "/api/sort/runs", None).await;
    assert_eq!(runs[0]["id"], run);
    assert_eq!(runs[0]["state"], "done");
    let (s, _) = env.call("POST", "/api/sort/propose", None).await;
    assert_eq!(s, 200);
}

#[tokio::test]
async fn accepting_applies_kind_thread_move_and_archive_without_by_hand_follow_ups() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let (dot, beta, gamma, alpha) = (topic_id(&topics, "dotfiles"), topic_id(&topics, "beta"), topic_id(&topics, "gamma"), topic_id(&topics, "alpha"));
    let beta_thread = topics.as_array().unwrap().iter().find(|t| t["id"] == beta).unwrap()["threads"][0]["id"].as_i64().unwrap();
    conversation::append(&env.state, Append { thread_id: beta_thread, kind: "user_text", role: "user", body: json!({"text": "remember the beta secret"}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    press(&env, thread, "dotfiles", "area", None, "recurring").await.unwrap();
    press(&env, thread, "beta", "thread_of", Some("dotfiles"), "belongs").await.unwrap();
    press(&env, thread, "gamma", "archive", None, "finished").await.unwrap();
    press(&env, thread, "alpha", "rename", Some("widget-builder"), "better name").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals", None).await;
    let id_of = |t: &str| props.as_array().unwrap().iter().find(|p| p["topic"] == t).unwrap()["id"].as_i64().unwrap();

    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("beta")), None).await;
    assert_eq!(s, 400);
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("dotfiles")), None).await;
    assert_eq!((s.as_u16(), v["state"].as_str()), (200, Some("accepted")));
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == dot).unwrap()["kind"], "area");
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("beta")), None).await;
    assert_eq!(s, 200, "{v}");
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let dot_view = topics.as_array().unwrap().iter().find(|t| t["id"] == dot).unwrap();
    assert_eq!(dot_view["threads"].as_array().unwrap().len(), 2);
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == beta).unwrap()["state"], "archived");
    let (_, hits) = env.call("GET", "/api/search?q=secret", None).await;
    assert_eq!(hits[0]["topic_id"], dot);
    let (_, items) = env.call("GET", &format!("/api/items?topic={dot}"), None).await;
    assert!(items.as_array().unwrap().is_empty());

    env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("gamma")), None).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == gamma).unwrap()["state"], "archived");

    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("alpha")), Some(json!({"target": "dotfiles"}))).await;
    assert_eq!(s, 409);
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("alpha")), Some(json!({"target": "widgets"}))).await;
    assert_eq!((s.as_u16(), v["target"].as_str()), (200, Some("widgets")));
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == alpha).unwrap()["name"], "widgets");
    assert_eq!(topics.as_array().unwrap().iter().find(|t| t["id"] == alpha).unwrap()["folder"], env.state.config.legacy_issues_dir.clone().unwrap().join("alpha").to_string_lossy().as_ref());
    assert!(env.state.config.legacy_issues_dir.clone().unwrap().join("alpha").is_dir());
    assert!(!env.state.config.legacy_issues_dir.clone().unwrap().join("widgets").exists());
    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{}/accept", id_of("alpha")), None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn merge_unifies_conversations_by_time_and_edits_can_change_the_action() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let thread_of = |name: &str| topics.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()["threads"][0]["id"].as_i64().unwrap();
    let (a, b) = (thread_of("alpha"), thread_of("beta"));
    for (t, text, ts) in [(a, "a-first", 1000), (b, "b-second", 2000), (a, "a-third", 3000), (b, "b-fourth", 4000)] {
        conversation::append(&env.state, Append { thread_id: t, kind: "user_text", role: "user", body: json!({"text": text}), internal: false, source_uuid: None, ts: Some(ts) }).await.unwrap();
    }
    press(&env, thread, "beta", "task", None, "x").await.unwrap();
    press(&env, thread, "gamma", "task", None, "x").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals", None).await;
    let beta = props.as_array().unwrap().iter().find(|p| p["topic"] == "beta").unwrap()["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{beta}/accept"), Some(json!({"action": "merge_into", "target": "alpha"}))).await;
    assert_eq!(s, 200, "{v}");
    let events = env.events(a).await;
    let texts: Vec<_> = events.iter().map(|e| e["body"]["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["a-first", "b-second", "a-third", "b-fourth"]);
    let seqs: Vec<_> = events.iter().map(|e| e["seq"].as_i64().unwrap()).collect();
    assert_eq!(seqs, [1, 2, 3, 4]);
    assert!(env.events(b).await.is_empty());
    let (_, hits) = env.call("GET", "/api/search?q=b-second", None).await;
    assert_eq!(hits[0]["thread_id"], a);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list.as_array().unwrap().iter().find(|t| t["name"] == "beta").unwrap()["state"], "archived");
    let gamma = props.as_array().unwrap().iter().find(|p| p["topic"] == "gamma").unwrap()["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{gamma}/refuse"), None).await;
    assert_eq!((s.as_u16(), v["state"].as_str()), (200, Some("refused")));
    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{gamma}/accept"), None).await;
    assert_eq!(s, 409);
    let (s, _) = env.call("POST", "/api/sort/proposals/999/refuse", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn busy_workers_block_a_merge() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let alpha_thread = topics.as_array().unwrap().iter().find(|t| t["name"] == "alpha").unwrap()["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{alpha_thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(alpha_thread, 2).await;
    env.idle(alpha_thread).await;
    env.state.workers.get(alpha_thread).unwrap().status_for_tests().working = true;
    press(&env, thread, "alpha", "merge_into", Some("beta"), "x").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals", None).await;
    let id = props[0]["id"].as_i64().unwrap();
    let (s, _) = env.call("POST", &format!("/api/sort/proposals/{id}/accept"), None).await;
    assert_eq!(s, 409);
    let (_, still) = env.call("GET", "/api/sort/proposals?state=pending", None).await;
    assert_eq!(still.as_array().unwrap().len(), 1);
    let _ = sort::ACTIONS;
}

use nier::db::transcripts as tq;
use nier::services::agent_keys;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn copy_tree(src: &Path, dst: &Path, root: &str) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let path = entry.unwrap().path();
        let target = dst.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target, root);
        } else {
            std::fs::write(&target, std::fs::read_to_string(&path).unwrap().replace("__ROOT__", root)).unwrap();
        }
    }
}

fn age_all(dir: &Path, secs: u64) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            age_all(&path, secs);
        } else {
            let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(secs)).unwrap();
        }
    }
}

struct Sx {
    env: common::Env,
    root: PathBuf,
}

async fn sql(env: &common::Env, q: &'static str, binds: &[&str]) {
    let mut query = sqlx::query(q);
    for b in binds {
        query = query.bind(b.to_string());
    }
    query.execute(&env.state.pool).await.unwrap();
}

fn in_json(path: &str) -> String {
    path.replace('\\', "\\\\")
}

fn add_session(cfg: &nier::config::Config, root: &str, id: &str, cwd: &str) {
    let template = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/transcripts/claude/-fixture-projects/c-unsorted.jsonl");
    let text = std::fs::read_to_string(template).unwrap().replace("__ROOT__/elsewhere/tool", &in_json(cwd)).replace("c-unsorted", id).replace("__ROOT__", &in_json(root));
    let dir = cfg.claude_projects_dir.join("-fixture-projects");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
}

async fn sessions_fixture() -> Sx {
    let env = common::env().await;
    let root = env.dir.path().to_path_buf();
    let r = root.to_string_lossy().to_string();
    let cfg = env.state.config.clone();
    let fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/transcripts");
    copy_tree(&fx.join("claude"), &cfg.claude_projects_dir, &in_json(&r));
    // The folders as Claude writes them: native paths.
    let app = root.join("repos").join("app");
    for (id, cwd) in [("x-app-1", app.join("src")), ("x-app-2", app.join("docs").join("deep")), ("c-unsorted", root.join("elsewhere").join("tool"))].map(|(id, cwd)| (id, cwd.to_string_lossy().into_owned())) {
        add_session(&cfg, &r, id, &cwd);
    }
    std::fs::create_dir_all(root.join("repos/app/.git")).unwrap();
    std::fs::create_dir_all(root.join("repos/app/src")).unwrap();
    std::fs::create_dir_all(root.join("elsewhere/.git")).unwrap();
    std::fs::create_dir_all(root.join("jobs/acme/repo")).unwrap();
    std::fs::write(root.join("jobs/acme/.job"), "").unwrap();
    age_all(&cfg.claude_projects_dir, 3600);
    std::fs::write(&cfg.private_paths_file, format!("# private\n{r}/private\n")).unwrap();
    for name in ["alpha", "beta", "gamma"] {
        env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    }
    for (name, folder) in [("alpha", "issues/alpha"), ("beta", "issues/beta")] {
        let id = nier::db::topics::get_topic_by_name(&env.state.pool, name).await.unwrap().unwrap().id.to_string();
        sql(&env, "INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'legacy')", &[&id, &format!("{r}/{folder}")]).await;
    }
    nier::services::transcripts::scan(&env.state, false).await.unwrap();
    Sx { env, root }
}

impl Sx {
    async fn row(&self, session: &str) -> tq::TranscriptRow {
        tq::find(&self.env.state.pool, "claude-code", session, "").await.unwrap().unwrap()
    }

    fn app(&self) -> String {
        self.root.join("repos").join("app").to_string_lossy().into_owned()
    }

    fn elsewhere(&self) -> String {
        self.root.join("elsewhere").to_string_lossy().into_owned()
    }

    async fn topic(&self, name: &str) -> nier::db::topics::TopicRow {
        nier::db::topics::get_topic_by_name(&self.env.state.pool, name).await.unwrap().unwrap()
    }

    async fn start(&self) -> (i64, i64) {
        let (s, run) = self.env.call("POST", "/api/sort/sessions/propose", None).await;
        assert_eq!(s, 200, "{run}");
        let (_, topics) = self.env.call("GET", "/api/topics", None).await;
        let scratch = topics.as_array().unwrap().iter().find(|t| t["id"] == run["topic_id"]).unwrap().clone();
        let thread = scratch["threads"][0]["id"].as_i64().unwrap();
        self.env.settle(thread).await;
        (run["id"].as_i64().unwrap(), thread)
    }

    async fn press(&self, thread: i64, data: Value, reason: &str) -> Result<Value, nier::error::ServiceError> {
        let worker = workers_q::live_for_thread(&self.env.state.pool, thread).await.unwrap().unwrap();
        buttons::press(&self.env.state, &worker, "propose-session-sort", reason, Some(data)).await
    }

    async fn pending(&self) -> Vec<Value> {
        let (_, list) = self.env.call("GET", "/api/sort/proposals?state=pending", None).await;
        list.as_array().unwrap().clone()
    }

    async fn applied(&self) -> Vec<Value> {
        let (_, list) = self.env.call("GET", "/api/sort/applied", None).await;
        list.as_array().unwrap().clone()
    }
}

fn read_json(p: PathBuf) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[tokio::test]
async fn uc_sort_1_inputs_group_by_repo_top_level_and_hide_private_and_job_rows() {
    let sx = sessions_fixture().await;
    let (run, _thread) = sx.start().await;
    let (_, runs) = sx.env.call("GET", "/api/sort/runs", None).await;
    assert_eq!((runs[0]["id"].as_i64().unwrap(), runs[0]["kind"].as_str(), runs[0]["folders"].as_i64()), (run, Some("sessions"), Some(4)));
    let (_, all_topics) = sx.env.call("GET", "/api/topics", None).await;
    let scratch = nier::services::topic_files::scratch_dir(&sx.env.state.config, runs[0]["topic_id"].as_i64().unwrap());
    let _ = &all_topics;
    let inputs = scratch.join("tmp/inputs");
    let index = read_json(inputs.join("index.json"));
    let groups: Vec<&str> = index.as_array().unwrap().iter().map(|g| g["group"].as_str().unwrap()).collect();
    assert_eq!(groups.len(), 4);
    assert!(groups.contains(&sx.app().as_str()) && groups.contains(&sx.elsewhere().as_str()));
    let app = index.as_array().unwrap().iter().find(|g| g["group"] == sx.app().as_str()).unwrap();
    assert_eq!(app["sessions"], 2);
    let file = read_json(scratch.join(app["file"].as_str().unwrap()));
    assert_eq!(file["session_count"], 2);
    let first = &file["sessions"][0];
    for key in ["id", "engine", "started", "ended", "user_msgs", "bytes", "title", "first_user"] {
        assert!(first.get(key).is_some(), "{key}");
    }
    assert_eq!(first["first_user"][0], "please look at the fixture x-app-1");
    let mut everything = String::new();
    for e in std::fs::read_dir(&inputs).unwrap() {
        everything += &std::fs::read_to_string(e.unwrap().path()).unwrap();
    }
    for hidden in ["c-private", "c-job", "jobs/acme", "private"] {
        assert!(!everything.contains(hidden), "{hidden} leaked into the inputs");
    }
    let topics = read_json(inputs.join("topics.json"));
    let names: Vec<&str> = topics.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"alpha") && names.contains(&"gamma") && !names.iter().any(|n| n.starts_with("sort-")));
    assert!(topics[0].get("goal").is_some() && topics[0].get("doc_page").is_some() && topics[0].get("state").is_some());
    let sent = sx.env.wait_sent("nier-1", 2).await;
    assert!(sent[1].contains("propose-session-sort") && sent[1].contains("4 groups") && sent[1].contains("under 5 user messages"));
    let (s, _) = sx.env.call("POST", "/api/sort/sessions/propose", None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn session_sort_with_nothing_unsorted_is_a_400_and_a_dry_run_counts_groups() {
    let env = common::env().await;
    let (s, v) = env.call("POST", "/api/sort/sessions/propose", None).await;
    assert_eq!(s, 400, "{v}");
    assert_eq!(nier::services::sort_sessions::input_count(&env.state).await.unwrap(), 0);
}

#[tokio::test]
async fn the_button_validates_group_action_target_sessions_and_state() {
    let sx = sessions_fixture().await;
    let (_run, thread) = sx.start().await;
    let app = sx.app();
    let a1 = sx.row("x-app-1").await.id;
    let other = sx.row("c-unsorted").await.id;
    let bad = [
        json!({"group": "/nowhere", "action": "cull"}),
        json!({"group": app, "action": "attach_session"}),
        json!({"group": app, "action": "attach_session", "target": "nope"}),
        json!({"group": app, "action": "new_topic", "target": "alpha"}),
        json!({"group": app, "action": "new_topic", "target": "a/b"}),
        json!({"group": app, "action": "thread_of", "target": "alpha"}),
        json!({"group": app, "action": "cull", "sessions": [other]}),
        json!({"group": app, "action": "cull", "sessions": "x"}),
        json!({"group": app, "action": "new_topic", "target": "fresh", "state": "done"}),
    ];
    for data in bad {
        assert!(sx.press(thread, data.clone(), "r").await.is_err(), "{data}");
    }
    let worker = workers_q::live_for_thread(&sx.env.state.pool, thread).await.unwrap().unwrap();
    assert!(buttons::press(&sx.env.state, &worker, "propose-session-sort", "r", Some(json!({"action": "cull"}))).await.is_err());
    assert!(sx.pending().await.is_empty());
    sx.press(thread, json!({"group": app, "action": "cull", "sessions": [a1]}), "throwaway").await.unwrap();
    sx.press(thread, json!({"group": app, "action": "cull", "sessions": [a1]}), "throwaway, said twice").await.unwrap();
    let list = sx.pending().await;
    assert_eq!(list.len(), 1);
    assert_eq!((list[0]["subject"].as_str(), list[0]["group_key"].as_str(), list[0]["reason"].as_str()), (Some("session_group"), Some(app.as_str()), Some("throwaway, said twice")));
    assert_eq!(list[0]["transcript_ids"], json!(format!("[{a1}]")));
    let (s, _) = sx.env.call("POST", "/api/sort/propose", None).await;
    assert_eq!(s, 409);
    let (s, _) = sx.env.call("POST", &format!("/api/sort/proposals/{}/accept", list[0]["id"]), Some(json!({"action": "area"}))).await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn uc_sort_2_accepting_attach_session_imports_the_group_into_the_topic_history_and_undoes() {
    let sx = sessions_fixture().await;
    let (_run, thread) = sx.start().await;
    let alpha = sx.topic("alpha").await;
    let alpha_thread = tq::first_thread(&sx.env.state.pool, alpha.id).await.unwrap().unwrap();
    sx.press(thread, json!({"group": sx.app(), "action": "attach_session", "target": "alpha"}), "same project").await.unwrap();
    let id = sx.pending().await[0]["id"].as_i64().unwrap();
    let (s, v) = sx.env.call("POST", &format!("/api/sort/accept-all"), Some(json!({"dry_run": true}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(sx.row("x-app-1").await.state, "unsorted");
    let (s, v) = sx.env.call("POST", &format!("/api/sort/proposals/{id}/accept"), None).await;
    assert_eq!((s.as_u16(), v["state"].as_str()), (200, Some("accepted")), "{v}");
    for session in ["x-app-1", "x-app-2"] {
        let r = sx.row(session).await;
        assert_eq!((r.state.as_str(), r.topic_id, r.thread_id), ("linked", Some(alpha.id), Some(alpha_thread)));
        assert!(r.imported_offset > 0);
    }
    assert_eq!(sx.row("c-unsorted").await.state, "unsorted");
    let (_, history) = sx.env.call("GET", &format!("/api/threads/{alpha_thread}/history"), None).await;
    let sessions: Vec<&str> = history.as_array().unwrap().iter().map(|h| h["session_id"].as_str().unwrap()).collect();
    assert!(sessions.contains(&"x-app-1") && sessions.contains(&"x-app-2"));
    let applied = sx.applied().await;
    assert_eq!((applied[0]["action"].as_str(), applied[0]["proposal_id"].as_i64(), applied[0]["topic_id"].as_i64(), applied[0]["actor"].as_str()), (Some("attach_session"), Some(id), Some(alpha.id), Some("rom")));
    let (s, v) = sx.env.call("POST", &format!("/api/sort/applied/{}/undo", applied[0]["id"]), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let r = sx.row("x-app-1").await;
    assert_eq!((r.state.as_str(), r.topic_id, r.imported_offset), ("unsorted", None, 0));
    let (_, history) = sx.env.call("GET", &format!("/api/threads/{alpha_thread}/history"), None).await;
    assert!(history.as_array().unwrap().iter().all(|h| h["session_id"] != "x-app-1"));
}

#[tokio::test]
async fn uc_sort_3_new_topic_creates_and_attaches_and_cull_marks_culled() {
    let sx = sessions_fixture().await;
    let (_run, thread) = sx.start().await;
    let a1 = sx.row("x-app-1").await.id;
    let a2 = sx.row("x-app-2").await.id;
    sx.press(thread, json!({"group": sx.app(), "action": "new_topic", "target": "app-work", "sessions": [a1]}), "a new subject").await.unwrap();
    sx.press(thread, json!({"group": sx.app(), "action": "cull", "sessions": [a2]}), "quick question, no files").await.unwrap();
    sx.press(thread, json!({"group": sx.elsewhere(), "action": "new_topic", "target": "tools", "state": "active"}), "tools").await.unwrap();
    let pending = sx.pending().await;
    assert_eq!(pending.len(), 3);
    let by = |action: &str, g: &str| pending.iter().find(|p| p["action"] == action && p["group_key"] == g).unwrap().clone();
    let (new_app, cull, tools) = (by("new_topic", &sx.app()), by("cull", &sx.app()), by("new_topic", &sx.elsewhere()));
    assert_eq!((new_app["topic_state"].as_str(), tools["topic_state"].as_str(), cull["topic_state"].as_str()), (Some("paused"), Some("active"), None));

    let (s, dry) = sx.env.call("POST", "/api/sort/accept-all", Some(json!({"dry_run": true}))).await;
    assert_eq!(s, 200);
    assert_eq!(dry.as_array().unwrap().len(), 3);
    assert!(nier::db::topics::get_topic_by_name(&sx.env.state.pool, "app-work").await.unwrap().is_none());

    let (s, v) = sx.env.call("POST", &format!("/api/sort/proposals/{}/accept", new_app["id"]), None).await;
    assert_eq!(s, 200, "{v}");
    let topic = sx.topic("app-work").await;
    assert_eq!((topic.kind.as_str(), topic.state.as_str()), ("task", "paused"));
    let r = sx.row("x-app-1").await;
    assert_eq!((r.state.as_str(), r.topic_id), ("linked", Some(topic.id)));
    assert_eq!(sx.row("x-app-2").await.state, "unsorted");

    let (s, v) = sx.env.call("POST", &format!("/api/sort/proposals/{}/accept", cull["id"]), None).await;
    assert_eq!(s, 200, "{v}");
    let r = sx.row("x-app-2").await;
    assert_eq!((r.state.as_str(), r.cull_reason.as_deref(), r.topic_id, r.imported_offset), ("culled", Some("quick question, no files"), None, 0));

    sx.env.call("POST", &format!("/api/sort/proposals/{}/accept", tools["id"]), None).await;
    assert_eq!(sx.topic("tools").await.state, "active");
    assert_eq!(sx.row("c-unsorted").await.state, "linked");

    let applied = sx.applied().await;
    let actions: Vec<&str> = applied.iter().map(|a| a["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["attach_session", "cull_session", "attach_session"]);
    let cull_applied = applied.iter().find(|a| a["action"] == "cull_session").unwrap();
    assert_eq!(cull_applied["proposal_id"], cull["id"]);
    let (s, _) = sx.env.call("POST", &format!("/api/sort/applied/{}/undo", cull_applied["id"]), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200);
    assert_eq!(sx.row("x-app-2").await.state, "unsorted");
}

#[tokio::test]
async fn an_edited_accept_can_change_the_session_action_and_a_stale_proposal_conflicts() {
    let sx = sessions_fixture().await;
    let (_run, thread) = sx.start().await;
    sx.press(thread, json!({"group": sx.app(), "action": "new_topic", "target": "app-work"}), "new").await.unwrap();
    let id = sx.pending().await[0]["id"].as_i64().unwrap();
    let (s, v) = sx.env.call("POST", &format!("/api/sort/proposals/{id}/accept"), Some(json!({"action": "attach_session", "target": "gamma"}))).await;
    assert_eq!((s.as_u16(), v["action"].as_str(), v["target"].as_str()), (200, Some("attach_session"), Some("gamma")), "{v}");
    sx.press(thread, json!({"group": sx.app(), "action": "cull"}), "again").await.unwrap_err();
    let (_, props) = sx.env.call("GET", "/api/sort/proposals?state=pending", None).await;
    assert!(props.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn uc_sort_7_accept_all_dry_run_lists_everything_and_changes_nothing_then_applies_and_reports_failures() {
    let sx = sessions_fixture().await;
    let (_run, thread) = sx.start().await;
    let gamma = sx.topic("gamma").await;
    sx.press(thread, json!({"group": sx.app(), "action": "attach_session", "target": "gamma"}), "same project").await.unwrap();
    sx.press(thread, json!({"group": sx.elsewhere(), "action": "new_topic", "target": "zeta"}), "zeta").await.unwrap();
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM sort_applied").fetch_one(&sx.env.state.pool).await.unwrap();
    let (s, dry) = sx.env.call("POST", "/api/sort/accept-all", None).await;
    assert_eq!(s, 200);
    let lines = dry.as_array().unwrap();
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| l["result"].as_str().unwrap().starts_with("would apply: ") && l.get("proposal_id").is_some() && l.get("action").is_some()));
    assert_eq!(lines.iter().find(|l| l["action"] == "attach_session").unwrap()["target"], "gamma");
    assert_eq!(sx.pending().await.len(), 2);
    assert_eq!(sx.row("x-app-1").await.state, "unsorted");
    assert!(nier::db::topics::get_topic_by_name(&sx.env.state.pool, "zeta").await.unwrap().is_none());
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM sort_applied").fetch_one(&sx.env.state.pool).await.unwrap();
    assert_eq!(before, after);

    sx.env.call("POST", "/api/topics", Some(json!({"name": "zeta", "kind": "task"}))).await;
    let (s, real) = sx.env.call("POST", "/api/sort/accept-all", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200);
    let results: Vec<&str> = real.as_array().unwrap().iter().map(|l| l["result"].as_str().unwrap()).collect();
    assert!(results[0].starts_with("applied: "), "{results:?}");
    assert!(results[1].starts_with("failed: "), "{results:?}");
    assert_eq!(sx.row("x-app-1").await.topic_id, Some(gamma.id));
    assert_eq!(sx.row("c-unsorted").await.state, "unsorted");
    assert_eq!(sx.pending().await.len(), 1);
    let (s, none) = sx.env.call("POST", "/api/sort/accept-all", Some(json!({"run_id": 9999, "dry_run": false}))).await;
    assert_eq!((s.as_u16(), none.as_array().unwrap().len()), (200, 0));
}

#[tokio::test]
async fn uc_sort_8_an_accepted_merge_moves_in_out_work_into_from_id_without_a_by_hand_item() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let (alpha, beta) = (topic_id(&topics, "alpha"), topic_id(&topics, "beta"));
    let (alpha_dir, beta_dir) = (env.topic_folder("alpha").await, env.topic_folder("beta").await);
    let (alpha_s, beta_s) = (nier::services::topic_files::scratch_dir(&env.state.config, alpha), nier::services::topic_files::scratch_dir(&env.state.config, beta));
    for (base, dir, name) in [(&beta_dir, "in", "spec.pdf"), (&beta_dir, "out", "report.html"), (&beta_s, "work", "plan.md")] {
        std::fs::create_dir_all(base.join(dir)).unwrap();
        std::fs::write(base.join(dir).join(name), name).unwrap();
    }
    press(&env, thread, "beta", "merge_into", Some("alpha"), "same work").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals", None).await;
    let id = props[0]["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{id}/accept"), None).await;
    assert_eq!(s, 200, "{v}");
    let from = format!("from-{beta}");
    for (to, src, dir, name) in [(&alpha_dir, &beta_dir, "in", "spec.pdf"), (&alpha_dir, &beta_dir, "out", "report.html"), (&alpha_s, &beta_s, "work", "plan.md")] {
        assert_eq!(std::fs::read_to_string(to.join(dir).join(&from).join(name)).unwrap(), name);
        assert!(!src.join(dir).join(name).exists());
    }
    let (_, items) = env.call("GET", &format!("/api/items?topic={alpha}"), None).await;
    assert!(items.as_array().unwrap().iter().all(|i| !i["text"].as_str().unwrap().contains("by hand")));
}

#[tokio::test]
async fn first_user_messages_come_from_transcripts_by_topic_or_topic_folder_and_skip_private_rows() {
    let env = fixture().await;
    let gamma = nier::db::topics::get_topic_by_name(&env.state.pool, "gamma").await.unwrap().unwrap();
    sql(&env, "INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, '/old/gamma-home', 'legacy')", &[&gamma.id.to_string()]).await;
    let pool = &env.state.pool;
    tq::upsert(pool, &row("g1", Some("/old/gamma-home"), "unsorted", None, 20, r#"["older gamma question"]"#)).await.unwrap();
    tq::upsert(pool, &row("g2", Some("/old/gamma-home"), "unsorted", None, 30, r#"["newer gamma question","second"]"#)).await.unwrap();
    tq::upsert(pool, &row("g3", Some("/old/gamma-home"), "private", None, 40, r#"["private words"]"#)).await.unwrap();
    tq::upsert(pool, &row("g4", Some("/other"), "unsorted", None, 50, r#"["not gamma"]"#)).await.unwrap();
    let (_, _) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let scratch = topics.as_array().unwrap().iter().find(|t| t["name"].as_str().unwrap().starts_with("sort-")).unwrap();
    let file = read_json(nier::services::topic_files::scratch_dir(&env.state.config, scratch["id"].as_i64().unwrap()).join("tmp/inputs/gamma.json"));
    assert_eq!(file["first_user_messages"], json!(["newer gamma question", "older gamma question"]));
}

struct AgentCaller<'a> {
    env: &'a common::Env,
    key: String,
}

impl AgentCaller<'_> {
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let auth = format!("Bearer {}", self.key);
        let (s, v) = self.env.call_with(method, path, body, &[("authorization", auth.as_str())]).await;
        (s.as_u16(), v)
    }
}

#[tokio::test]
async fn agent_twins_propose_sessions_and_accept_all_are_dry_by_default_logged_and_write_scoped() {
    let sx = sessions_fixture().await;
    let write = AgentCaller { env: &sx.env, key: agent_keys::create(&sx.env.state.pool, "sorter", "write").await.unwrap() };
    let read = AgentCaller { env: &sx.env, key: agent_keys::create(&sx.env.state.pool, "reader", "read").await.unwrap() };
    assert_eq!(read.call("POST", "/api/agent/sort/sessions/propose", None).await.0, 403);
    assert_eq!(read.call("POST", "/api/agent/sort/accept-all", Some(json!({"dry_run": false}))).await.0, 403);
    assert_eq!(sx.env.call("POST", "/api/agent/sort/accept-all", None).await.0, 401);
    let (s, v) = write.call("POST", "/api/agent/sort/sessions/propose", None).await;
    assert_eq!((s, v["dry_run"].clone(), v["inputs"].clone()), (200, json!(true), json!(4)));
    let (_, runs) = write.call("GET", "/api/agent/sort/runs", None).await;
    assert!(runs.as_array().unwrap().is_empty());
    let (s, v) = write.call("POST", "/api/agent/sort/sessions/propose", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let run = v["run"]["id"].as_i64().unwrap();
    let (s, _) = write.call("POST", "/api/agent/sort/sessions/propose", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 409);
    let thread = {
        let (_, topics) = sx.env.call("GET", "/api/topics", None).await;
        topics.as_array().unwrap().iter().find(|t| t["id"] == v["run"]["topic_id"]).unwrap()["threads"][0]["id"].as_i64().unwrap()
    };
    sx.env.settle(thread).await;
    sx.press(thread, json!({"group": sx.app(), "action": "attach_session", "target": "alpha"}), "same project").await.unwrap();
    let (s, props) = write.call("GET", &format!("/api/agent/sort/proposals?state=pending&run={run}"), None).await;
    assert_eq!((s, props.as_array().unwrap().len()), (200, 1));
    assert_eq!(props[0]["group_key"], sx.app().as_str());
    let (s, dry) = write.call("POST", "/api/agent/sort/accept-all", Some(json!({"run_id": run}))).await;
    assert_eq!(s, 200);
    assert!(dry[0]["result"].as_str().unwrap().starts_with("would apply: "));
    assert_eq!(sx.row("x-app-1").await.state, "unsorted");
    let (s, real) = write.call("POST", "/api/agent/sort/accept-all", Some(json!({"run_id": run, "dry_run": false}))).await;
    assert_eq!(s, 200, "{real}");
    assert!(real[0]["result"].as_str().unwrap().starts_with("applied: "));
    assert_eq!(sx.row("x-app-2").await.state, "linked");
    let (_, writes) = write.call("GET", "/api/agent/writes", None).await;
    let routes: Vec<&str> = writes.as_array().unwrap().iter().map(|w| w["route"].as_str().unwrap()).collect();
    assert!(routes.contains(&"POST /api/agent/sort/accept-all") && routes.contains(&"POST /api/agent/sort/sessions/propose"));
    let (_, applied) = write.call("GET", "/api/agent/sort/applied", None).await;
    assert_eq!(applied[0]["actor"], "agent:sorter");
    let (s, v) = write.call("POST", &format!("/api/agent/undo/{}", applied[0]["id"]), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(sx.row("x-app-1").await.state, "unsorted");
}

#[tokio::test]
async fn migration_0011_keeps_every_proposal_and_the_applied_links() {
    use sqlx::Executor;
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let (before, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| p.file_name().unwrap().to_string_lossy().as_ref() < "0011");
    assert_eq!(before.len(), 10);
    for f in &before {
        pool.execute(sqlx::raw_sql(sqlx::AssertSqlSafe(std::fs::read_to_string(f).unwrap()))).await.unwrap();
    }
    for t in 1..=12 {
        pool.execute(sqlx::AssertSqlSafe(format!("INSERT INTO topics (name, kind, folder, created, updated) VALUES ('t{t}', 'task', '/f/t{t}', {t}, {t})"))).await.unwrap();
    }
    for r in 1..=6 {
        pool.execute(sqlx::AssertSqlSafe(format!("INSERT INTO sort_runs (topic_id, folders, created) VALUES ({r}, 12, {r})"))).await.unwrap();
    }
    let actions = ["area", "thread_of", "task", "archive", "merge_into", "rename"];
    let states = ["pending", "accepted", "refused", "failed"];
    for n in 0..72i64 {
        let run = 1 + n % 6;
        let topic = 1 + n / 6;
        let a = actions[(n % 6) as usize];
        let st = states[(n % 4) as usize];
        let target = if n % 3 == 0 { "'tgt'" } else { "NULL" };
        let decided = if st == "pending" { "NULL".to_string() } else { format!("{}", 100 + n) };
        pool.execute(sqlx::AssertSqlSafe(format!("INSERT INTO sort_proposals (id, run_id, topic_id, action, target, reason, state, applied_note, created, decided) VALUES ({}, {run}, {topic}, '{a}', {target}, 'reason {n}', '{st}', 'note {n}', {}, {decided})", n + 1, 10 + n))).await.unwrap();
    }
    let seeded: i64 = sqlx::query_scalar("SELECT count(*) FROM sort_proposals").fetch_one(&pool).await.unwrap();
    assert_eq!(seeded, 72);
    let old: Vec<(i64, i64, i64, String, Option<String>, String, String, Option<String>, i64, Option<i64>)> = sqlx::query_as("SELECT id, run_id, topic_id, action, target, reason, state, applied_note, created, decided FROM sort_proposals ORDER BY id").fetch_all(&pool).await.unwrap();
    pool.execute("INSERT INTO sort_applied (proposal_id, action, topic_id, before_json, after_json, actor, applied) VALUES (1, 'rename', 1, '{}', '{}', 'rom', 5), (NULL, 'cull_session', NULL, '{}', '{}', 'rom', 6)").await.unwrap();
    let m = rest.iter().find(|p| p.file_name().unwrap().to_string_lossy().starts_with("0011")).unwrap();
    let mut tx = pool.begin().await.unwrap();
    tx.execute(sqlx::raw_sql(sqlx::AssertSqlSafe(std::fs::read_to_string(m).unwrap()))).await.unwrap();
    tx.commit().await.unwrap();
    let new: Vec<(i64, i64, i64, String, Option<String>, String, String, Option<String>, i64, Option<i64>)> = sqlx::query_as("SELECT id, run_id, topic_id, action, target, reason, state, applied_note, created, decided FROM sort_proposals ORDER BY id").fetch_all(&pool).await.unwrap();
    assert_eq!(old, new);
    let extra: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as("SELECT subject, group_key, transcript_ids FROM sort_proposals").fetch_all(&pool).await.unwrap();
    assert!(extra.iter().all(|e| e.0 == "topic" && e.1.is_none() && e.2.is_none()));
    let linked: i64 = sqlx::query_scalar("SELECT count(*) FROM sort_applied a JOIN sort_proposals p ON p.id = a.proposal_id").fetch_one(&pool).await.unwrap();
    assert_eq!(linked, 1);
    let fk: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check").fetch_all(&pool).await.unwrap();
    assert!(fk.is_empty(), "{fk:?}");
    pool.execute("INSERT INTO sort_proposals (run_id, subject, group_key, transcript_ids, action, reason, created) VALUES (1, 'session_group', '/g', '[1]', 'cull', 'r', 1)").await.unwrap();
    pool.execute("INSERT INTO sort_proposals (run_id, subject, group_key, transcript_ids, action, reason, created) VALUES (1, 'session_group', '/g', '[2]', 'new_topic', 'r', 1)").await.unwrap();
    assert!(pool.execute("INSERT INTO sort_proposals (run_id, subject, group_key, transcript_ids, action, reason, created) VALUES (1, 'session_group', '/g', '[2]', 'cull', 'r', 1)").await.is_err());
    assert!(pool.execute("INSERT INTO sort_proposals (run_id, topic_id, action, reason, created) VALUES (1, 1, 'rename', 'dup', 1)").await.is_err());
    assert!(pool.execute("INSERT INTO sort_proposals (run_id, action, reason, created) VALUES (1, 'cull', 'no subject', 1)").await.is_err());
}

#[tokio::test]
async fn a_sort_run_topic_takes_no_slot_and_is_archived_with_its_worker_stopped_when_the_run_ends() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let topic = nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id;
    let (_, slots) = env.call("GET", "/api/slots", None).await;
    assert!(!slots["slots"].as_array().unwrap().iter().any(|s| *s == json!(topic)));
    env.settle(thread).await;
    env.wait_events(thread, 2).await;
    let worker = workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().unwrap();
    buttons::press(&env.state, &worker, "done", "all sorted", None).await.unwrap();
    let t = nier::db::topics::get_topic(&env.state.pool, topic).await.unwrap().unwrap();
    assert_eq!(t.state, "archived");
    assert!(workers_q::live_for_thread(&env.state.pool, thread).await.unwrap().is_none());
    let (_, slots) = env.call("GET", "/api/slots", None).await;
    assert!(!slots["slots"].as_array().unwrap().iter().any(|s| *s == json!(topic)));
}

#[tokio::test]
async fn a_merged_topic_hands_its_slot_to_the_target_or_frees_it() {
    let env = fixture().await;
    let (_, thread) = start(&env).await;
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let (alpha, beta, gamma) = (topic_id(&topics, "alpha"), topic_id(&topics, "beta"), topic_id(&topics, "gamma"));
    let mut slots = vec![Value::Null; 20];
    slots[3] = json!(beta);
    slots[5] = json!(alpha);
    slots[8] = json!(gamma);
    let (s, v) = env.call("PUT", "/api/slots", Some(json!({"slots": slots}))).await;
    assert_eq!(s, 200, "{v}");
    env.call("POST", "/api/slots/4/pin", Some(json!({"pinned": true}))).await;
    press(&env, thread, "beta", "merge_into", Some("alpha"), "x").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals", None).await;
    let id = props.as_array().unwrap().iter().find(|p| p["topic"] == "beta").unwrap()["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{id}/accept"), None).await;
    assert_eq!(s, 200, "{v}");
    let (_, v) = env.call("GET", "/api/slots", None).await;
    assert_eq!((v["slots"][3].clone(), v["pinned"][3].clone(), v["slots"][5].as_i64()), (Value::Null, json!(false), Some(alpha)), "{v}");
    let mut slots = vec![Value::Null; 20];
    slots[8] = json!(gamma);
    env.call("PUT", "/api/slots", Some(json!({"slots": slots}))).await;
    env.call("POST", "/api/slots/9/pin", Some(json!({"pinned": true}))).await;
    press(&env, thread, "gamma", "merge_into", Some("alpha"), "x").await.unwrap();
    let (_, props) = env.call("GET", "/api/sort/proposals?state=pending", None).await;
    let id = props.as_array().unwrap().iter().find(|p| p["topic"] == "gamma").unwrap()["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/proposals/{id}/accept"), None).await;
    assert_eq!(s, 200, "{v}");
    let (_, v) = env.call("GET", "/api/slots", None).await;
    assert_eq!((v["slots"][8].as_i64(), v["pinned"][8].clone()), (Some(alpha), json!(true)), "{v}");
    assert_eq!(v["slots"].as_array().unwrap().iter().filter(|t| t.as_i64() == Some(alpha)).count(), 1);
}
