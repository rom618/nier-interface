mod common;
use nier::db::transcripts as tq;
use nier::services::agent_keys;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, SystemTime};

struct Fx {
    env: common::Env,
}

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

fn set_age(path: &Path, secs: u64) {
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(secs)).unwrap();
}

fn age_all(dir: &Path, secs: u64) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            age_all(&path, secs);
        } else {
            set_age(&path, secs);
        }
    }
}

async fn topic(env: &common::Env, name: &str, kind: &str) -> (i64, i64) {
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": kind}))).await;
    assert_eq!(s, 200, "{t}");
    (t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

async fn sql(env: &common::Env, q: &'static str, binds: &[&str]) {
    let mut query = sqlx::query(q);
    for b in binds {
        query = query.bind(b.to_string());
    }
    query.execute(&env.state.pool).await.unwrap();
}

struct Ids {
    alpha: (i64, i64),
    beta: (i64, i64),
}

async fn fixture() -> (Fx, Ids) {
    let env = common::env().await;
    let root = env.dir.path().to_path_buf();
    let r = root.to_string_lossy().to_string();
    let in_json = r.replace('\\', "\\\\");
    let fx_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/transcripts");
    let cfg = env.state.config.clone();
    copy_tree(&fx_dir.join("claude"), &cfg.claude_projects_dir, &in_json);
    copy_tree(&fx_dir.join("pi"), &cfg.pi_sessions_dir, &in_json);
    copy_tree(&fx_dir.join("codex/sessions"), &cfg.codex_sessions_dirs[0], &in_json);
    copy_tree(&fx_dir.join("codex/archived_sessions"), &cfg.codex_sessions_dirs[1], &in_json);
    for d in [&cfg.claude_projects_dir, &cfg.pi_sessions_dir, &cfg.codex_sessions_dirs[0], &cfg.codex_sessions_dirs[1]] {
        age_all(d, 3600);
    }
    std::fs::write(&cfg.private_paths_file, format!("# private\n{r}/private\n")).unwrap();
    std::fs::create_dir_all(root.join("jobs/acme/repo")).unwrap();
    std::fs::write(root.join("jobs/acme/.job"), "").unwrap();
    let alpha = topic(&env, "alpha", "task").await;
    let beta = topic(&env, "beta", "task").await;
    sql(&env, "INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'legacy')", &[&alpha.0.to_string(), &format!("{r}/old/alpha-old")]).await;
    sql(&env, "INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'legacy')", &[&alpha.0.to_string(), &format!("{r}/issues/alpha")]).await;
    sql(&env, "INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'legacy')", &[&beta.0.to_string(), &format!("{r}/issues/beta")]).await;
    (Fx { env }, Ids { alpha, beta })
}


impl Fx {
    async fn call(&self, key: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let auth = format!("Bearer {key}");
        let (s, v) = self.env.call_with(method, path, body, &[("authorization", auth.as_str())]).await;
        (s.as_u16(), v)
    }

    async fn row(&self, session: &str) -> tq::TranscriptRow {
        tq::find(&self.env.state.pool, "claude-code", session, "").await.unwrap().unwrap()
    }
}

async fn ready() -> (Fx, Ids, String) {
    let (fx, ids) = fixture().await;
    let key = agent_keys::create(&fx.env.state.pool, "agent", "write").await.unwrap();
    let (s, v) = fx.call(&key, "POST", "/api/agent/transcripts/scan", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    (fx, ids, key)
}

#[tokio::test]
async fn transcripts_list_filters_and_scan_dry_run_is_the_default() {
    let (fx, ids, key) = ready().await;
    let (_, unsorted) = fx.call(&key, "GET", "/api/agent/transcripts?state=unsorted", None).await;
    assert!(unsorted.as_array().unwrap().iter().any(|t| t["session_id"] == "c-unsorted"));
    assert!(unsorted.as_array().unwrap().iter().all(|t| t["state"] == "unsorted" && t.get("path").is_none()));
    let (_, linked) = fx.call(&key, "GET", &format!("/api/agent/transcripts?topic={}&state=linked", ids.alpha.0), None).await;
    assert!(linked.as_array().unwrap().iter().any(|t| t["session_id"] == "c-alpha-1"));
    let (_, none) = fx.call(&key, "GET", "/api/agent/transcripts?state=unsorted&limit=1", None).await;
    assert_eq!(none.as_array().unwrap().len(), 1);
    assert_eq!(fx.call(&key, "GET", "/api/agent/transcripts?state=weird", None).await.0, 400);
    let (s, v) = fx.call(&key, "POST", "/api/agent/transcripts/scan", None).await;
    assert_eq!((s, v["dry_run"].as_bool()), (200, Some(true)));
    let log = fx.env.call("GET", "/api/agent-writes", None).await.1;
    assert_eq!(log.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn attach_imports_into_the_topic_history_and_undo_detaches() {
    let (fx, ids, key) = ready().await;
    let row = fx.row("c-unsorted").await;
    assert_eq!(row.state, "unsorted");
    let path = format!("/api/agent/transcripts/{}/attach", row.id);
    let (s, plan) = fx.call(&key, "POST", &path, Some(json!({"topic": "beta"}))).await;
    assert_eq!((s, plan["dry_run"].as_bool(), plan["changed"].as_bool()), (200, Some(true), Some(true)), "{plan}");
    assert_eq!(fx.row("c-unsorted").await.state, "unsorted");
    let (s, v) = fx.call(&key, "POST", &path, Some(json!({"topic": "beta", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let applied = v["id"].as_i64().unwrap();
    let after = fx.row("c-unsorted").await;
    assert_eq!((after.state.as_str(), after.topic_id, after.thread_id), ("linked", Some(ids.beta.0), Some(ids.beta.1)));
    let (_, hist) = fx.env.call("GET", &format!("/api/threads/{}/history", ids.beta.1), None).await;
    let entry = hist.as_array().unwrap().iter().find(|e| e["session_id"] == "c-unsorted").unwrap();
    assert!(entry["events"].as_i64().unwrap() > 0);
    let (_, again) = fx.call(&key, "POST", &path, Some(json!({"topic": "beta", "dry_run": false}))).await;
    assert_eq!(again["changed"], false);
    let (_, list) = fx.call(&key, "GET", "/api/agent/sort/applied", None).await;
    assert_eq!((list[0]["action"].as_str(), list[0]["actor"].as_str()), (Some("attach_session"), Some("agent:agent")));
    let (s, v) = fx.call(&key, "POST", &format!("/api/agent/undo/{applied}"), Some(json!({}))).await;
    assert_eq!((s, v["undone"].as_bool()), (200, Some(false)));
    assert_eq!(fx.row("c-unsorted").await.state, "linked");
    let (s, v) = fx.call(&key, "POST", &format!("/api/agent/undo/{applied}"), Some(json!({"dry_run": false}))).await;
    assert_eq!((s, v["undone"].as_bool()), (200, Some(true)), "{v}");
    let back = fx.row("c-unsorted").await;
    assert_eq!((back.state.as_str(), back.topic_id, back.imported_offset), ("unsorted", None, 0));
    let (_, hist) = fx.env.call("GET", &format!("/api/threads/{}/history", ids.beta.1), None).await;
    assert!(hist.as_array().unwrap().iter().all(|e| e["session_id"] != "c-unsorted"));
    assert_eq!(nier::db::events::count_of_transcript(&fx.env.state.pool, row.id).await.unwrap(), 0);
}

#[tokio::test]
async fn uc_attach_thread_1_attach_to_a_chosen_thread_and_undo_detaches() {
    let (fx, ids, key) = ready().await;
    let second = nier::db::topics::insert_thread(&fx.env.state.pool, ids.beta.0, None, "Second line", 0, "claude-code", 1).await.unwrap();
    let row = fx.row("c-unsorted").await;
    let path = format!("/api/agent/transcripts/{}/attach", row.id);
    let (s, plan) = fx.call(&key, "POST", &path, Some(json!({"topic": "beta", "thread": "Second line"}))).await;
    assert_eq!(s, 200, "{plan}");
    assert!(plan["plan"][0].as_str().unwrap().contains("thread Second line of beta"), "{plan}");
    assert_eq!(fx.row("c-unsorted").await.state, "unsorted");
    let (s, v) = fx.call(&key, "POST", &path, Some(json!({"topic": "beta", "thread": "Second line", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let applied = v["id"].as_i64().unwrap();
    let after = fx.row("c-unsorted").await;
    assert_eq!((after.state.as_str(), after.topic_id, after.thread_id), ("linked", Some(ids.beta.0), Some(second.id)));
    let (_, again) = fx.call(&key, "POST", &path, Some(json!({"topic": "beta", "thread": second.id.to_string(), "dry_run": false}))).await;
    assert_eq!(again["changed"], false);
    let (s, v) = fx.call(&key, "POST", &format!("/api/agent/undo/{applied}"), Some(json!({"dry_run": false}))).await;
    assert_eq!((s, v["undone"].as_bool()), (200, Some(true)), "{v}");
    let back = fx.row("c-unsorted").await;
    assert_eq!((back.state.as_str(), back.topic_id, back.thread_id), ("unsorted", None, None));
    let (s, v) = fx.call(&key, "POST", &path, Some(json!({"topic": "beta", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(fx.row("c-unsorted").await.thread_id, Some(ids.beta.1));
}

#[tokio::test]
async fn uc_attach_thread_2_an_unknown_thread_is_404_and_changes_nothing() {
    let (fx, _ids, key) = ready().await;
    let row = fx.row("c-unsorted").await;
    let path = format!("/api/agent/transcripts/{}/attach", row.id);
    let (s, v) = fx.call(&key, "POST", &path, Some(json!({"topic": "beta", "thread": "nope", "dry_run": false}))).await;
    assert_eq!(s, 404, "{v}");
    assert_eq!(fx.row("c-unsorted").await.state, "unsorted");
}

#[tokio::test]
async fn cull_and_its_undo_and_the_guards() {
    let (fx, _ids, key) = ready().await;
    let row = fx.row("c-unsorted").await;
    let path = format!("/api/agent/transcripts/{}/cull", row.id);
    assert_eq!(fx.call(&key, "POST", &path, Some(json!({"dry_run": false}))).await.0, 400);
    let (s, v) = fx.call(&key, "POST", &path, Some(json!({"reason": "quick question", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let culled = fx.row("c-unsorted").await;
    assert_eq!((culled.state.as_str(), culled.cull_reason.as_deref()), ("culled", Some("quick question")));
    let (_, again) = fx.call(&key, "POST", &path, Some(json!({"reason": "x", "dry_run": false}))).await;
    assert_eq!(again["changed"], false);
    let id = v["id"].as_i64().unwrap();
    let (s, _) = fx.call(&key, "POST", &format!("/api/agent/undo/{id}"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200);
    assert_eq!(fx.row("c-unsorted").await.state, "unsorted");
    for s in ["c-job"] {
        let r = fx.row(s).await;
        let (code, _) = fx.call(&key, "POST", &format!("/api/agent/transcripts/{}/cull", r.id), Some(json!({"reason": "x", "dry_run": false}))).await;
        assert_eq!(code, 400, "{s}");
    }
    assert_eq!(fx.call(&key, "POST", "/api/agent/transcripts/9999/attach", Some(json!({"topic": "beta"}))).await.0, 404);
    assert_eq!(fx.call(&key, "POST", &format!("/api/agent/transcripts/{}/attach", row.id), Some(json!({"topic": "nope"}))).await.0, 404);
}

#[tokio::test]
async fn group_attach_takes_every_unsorted_session_of_a_start_cwd() {
    let (fx, ids, key) = ready().await;
    let row = fx.row("c-unsorted").await;
    let group = row.start_cwd.clone().unwrap();
    let (_, listed) = fx.call(&key, "GET", &format!("/api/agent/transcripts?state=unsorted&group={}", group.replace('\\', "%5C").replace('/', "%2F")), None).await;
    assert!(!listed.as_array().unwrap().is_empty());
    let (s, plan) = fx.call(&key, "POST", "/api/agent/transcripts/groups/attach", Some(json!({"group": group, "topic": "alpha"}))).await;
    assert_eq!(s, 200, "{plan}");
    assert_eq!(fx.row("c-unsorted").await.state, "unsorted");
    let (s, v) = fx.call(&key, "POST", "/api/agent/transcripts/groups/attach", Some(json!({"group": group, "topic": "alpha", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(fx.row("c-unsorted").await.topic_id, Some(ids.alpha.0));
    assert_eq!(fx.call(&key, "POST", "/api/agent/transcripts/groups/attach", Some(json!({"group": "/nowhere", "topic": "alpha"}))).await.0, 404);
}

#[tokio::test]
async fn thread_events_page_by_cursor_and_hide_imported_ones() {
    let (fx, ids, key) = ready().await;
    for (i, t) in ["one", "two", "three"].iter().enumerate() {
        nier::services::conversation::append(&fx.env.state, nier::services::conversation::Append { thread_id: ids.alpha.1, kind: "user_text", role: "user", body: json!({"text": t}), internal: false, source_uuid: None, ts: Some(1000 + i as i64) }).await.unwrap();
    }
    let (s, page) = fx.call(&key, "GET", &format!("/api/agent/threads/{}/events?limit=2", ids.alpha.1), None).await;
    assert_eq!(s, 200);
    let page = page.as_array().unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[0]["body"]["text"], "one");
    let cursor = page[1]["id"].as_i64().unwrap();
    let (_, next) = fx.call(&key, "GET", &format!("/api/agent/threads/{}/events?after={cursor}", ids.alpha.1), None).await;
    assert_eq!(next.as_array().unwrap().len(), 1);
    assert_eq!(next[0]["body"]["text"], "three");
    assert_eq!(fx.call(&key, "GET", "/api/agent/threads/9999/events", None).await.0, 404);
}

#[tokio::test]
async fn folders_info_goal_and_needs_you_through_agent_routes() {
    let (fx, ids, key) = ready().await;
    let (_, t) = fx.call(&key, "POST", "/api/agent/topics", Some(json!({"name": "fresh", "kind": "task", "goal": "do the thing"}))).await;
    assert_eq!(t["topic"]["goal"], "do the thing");
    let id = t["topic"]["id"].as_i64().unwrap();
    let (s, v) = fx.call(&key, "POST", &format!("/api/agent/topics/{id}/info"), Some(json!({"notes": "long notes", "doc_page": "notes/topics/fresh.md"}))).await;
    assert_eq!(s, 400, "{v}");
    let (s, v) = fx.call(&key, "POST", &format!("/api/agent/topics/fresh/info"), Some(json!({"notes": "long notes"}))).await;
    assert_eq!((s, v["changed"].as_bool(), v["topic"]["notes"].as_str()), (200, Some(true), Some("long notes")));
    let (_, same) = fx.call(&key, "POST", &format!("/api/agent/topics/fresh/info"), Some(json!({"notes": "long notes"}))).await;
    assert_eq!(same["changed"], false);
    assert_eq!(fx.call(&key, "POST", &format!("/api/agent/topics/fresh/info"), Some(json!({"goal": "a\nb"}))).await.0, 400);
    let (_, list) = fx.call(&key, "GET", "/api/agent/topics", None).await;
    assert!(list.as_array().unwrap().iter().all(|t| t.get("notes").is_none()));
    let (_, one) = fx.call(&key, "GET", "/api/agent/topics/fresh", None).await;
    assert_eq!(one["notes"], "long notes");
    let (_, needs) = fx.call(&key, "GET", "/api/agent/topics?needs_you=true", None).await;
    assert!(needs.as_array().unwrap().is_empty());
    let it = nier::services::items::create(&fx.env.state, nier::db::items::NewItem { kind: "question".into(), short: "q".into(), text: "q".into(), topic_id: Some(ids.beta.0), blocking: true, allow_other: true, ..Default::default() }).await.unwrap();
    let _ = it;
    let (_, needs) = fx.call(&key, "GET", "/api/agent/topics?needs_you=true", None).await;
    assert_eq!(needs.as_array().unwrap().len(), 1);
    assert_eq!(needs[0]["name"], "beta");
    let topic = nier::db::topics::get_topic(&fx.env.state.pool, id).await.unwrap().unwrap();
    let dir = std::path::PathBuf::from(&topic.folder);
    std::fs::write(dir.join("out/report.html"), "<p>r</p>").unwrap();
    std::fs::write(dir.join("in/spec.txt"), "spec").unwrap();
    std::fs::write(nier::services::topic_files::scratch_dir(&fx.env.state.config, id).join("work/plan.md"), "plan").unwrap();
    let (s, files) = fx.call(&key, "GET", "/api/agent/topics/fresh/folder?dir=out", None).await;
    assert_eq!((s, files[0]["path"].as_str()), (200, Some("out/report.html")));
    assert_eq!(fx.call(&key, "GET", "/api/agent/topics/fresh/folder?dir=work", None).await.0, 400);
    assert_eq!(fx.call(&key, "GET", "/api/agent/topics/fresh/folder?dir=in", None).await.0, 200);
    let auth = format!("Bearer {key}");
    let res = fx.env.app_get("/api/agent/topics/fresh/folder/raw?path=out/report.html", &auth).await;
    assert_eq!(res, (200, "<p>r</p>".to_string()));
    for bad in ["work/plan.md", "out/../work/plan.md", "../x"] {
        let (code, _) = fx.env.app_get(&format!("/api/agent/topics/fresh/folder/raw?path={bad}"), &auth).await;
        assert_eq!(code, 400, "{bad}");
    }
    let (code, _) = fx.env.app_get("/api/agent/topics/fresh/folder/raw?path=out/missing.txt", &auth).await;
    assert_eq!(code, 404);
}

#[tokio::test]
async fn todo_import_through_the_agent_route_plans_then_applies_and_is_logged() {
    let (fx, _ids, key) = ready().await;
    let docs = fx.env.state.config.docs_repos[0].clone();
    std::fs::create_dir_all(docs.join("topics")).unwrap();
    std::fs::write(docs.join("topics/widgets.md"), "---\nname: widgets\nsummary: s\nstatus: active\nowner: rom\n---\n# W\n\n## Open\n\n- [ ] ship the widget\n").unwrap();
    let before = fx.env.call("GET", "/api/agent-writes", None).await.1.as_array().unwrap().len();
    let (s, plan) = fx.call(&key, "POST", "/api/agent/todo/import", None).await;
    assert_eq!((s, plan["dry_run"].as_bool()), (200, Some(true)), "{plan}");
    assert_eq!(plan["added"], 1);
    assert!(fx.env.call("GET", "/api/agent-writes", None).await.1.as_array().unwrap().len() == before);
    assert!(nier::db::topics::get_topic_by_name(&fx.env.state.pool, "widgets").await.unwrap().is_none());
    assert_eq!(fx.call(&key, "POST", "/api/agent/todo/import", Some(json!({"map": {"nope:1": "general"}}))).await.0, 400);
    let (s, v) = fx.call(&key, "POST", "/api/agent/todo/import", Some(json!({"dry_run": false}))).await;
    assert_eq!((s, v["added"].as_i64()), (200, Some(1)), "{v}");
    assert!(nier::db::topics::get_topic_by_name(&fx.env.state.pool, "widgets").await.unwrap().is_some());
    let (_, again) = fx.call(&key, "POST", "/api/agent/todo/import", Some(json!({"dry_run": false}))).await;
    assert_eq!(again["added"], 0);
    let (_, items) = fx.call(&key, "GET", "/api/agent/items?topic=widgets", None).await;
    assert_eq!(items.as_array().unwrap().len(), 1);
    let log = fx.env.call("GET", "/api/agent-writes", None).await.1;
    assert!(log.as_array().unwrap().iter().any(|l| l["route"] == "POST /api/agent/todo/import"));
    let reader = agent_keys::create(&fx.env.state.pool, "ro", "read").await.unwrap();
    assert_eq!(fx.call(&reader, "POST", "/api/agent/todo/import", Some(json!({"dry_run": false}))).await.0, 403);
}

#[tokio::test]
async fn agent_move_defaults_to_dry_run() {
    let (fx, _, key) = ready().await;
    let area = topic(&fx.env, "area-x", "area").await.0;
    let (s, t) = fx.env.call("POST", "/api/topics", Some(json!({"name": "second-x", "kind": "area", "parent_topic": area}))).await;
    assert_eq!(s, 200, "{t}");
    let second = t["threads"][1]["id"].as_i64().unwrap();
    let (other, _) = topic(&fx.env, "other-x", "task").await;
    let path = format!("/api/agent/threads/{second}/move");
    let (s, v) = fx.call(&key, "POST", &path, Some(json!({"to": "other-x"}))).await;
    assert_eq!((s, v["dry_run"].as_bool(), v["changed"].as_bool()), (200, Some(true), Some(true)), "{v}");
    let (_, list) = fx.env.call("GET", "/api/topics", None).await;
    let n = |id: i64| list.as_array().unwrap().iter().find(|t| t["id"] == id).unwrap()["threads"].as_array().unwrap().len();
    assert_eq!((n(area), n(other)), (2, 1));
    let (s, v) = fx.call(&key, "POST", &path, Some(json!({"to": "other-x", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let (_, list) = fx.env.call("GET", "/api/topics", None).await;
    let n = |id: i64| list.as_array().unwrap().iter().find(|t| t["id"] == id).unwrap()["threads"].as_array().unwrap().len();
    assert_eq!((n(area), n(other)), (1, 2));
    let log = fx.env.call("GET", "/api/agent-writes", None).await.1;
    assert!(log.as_array().unwrap().iter().any(|w| w["route"].as_str().unwrap_or("").contains("/threads/{id}/move")));
    assert_eq!(fx.call(&key, "POST", "/api/agent/threads/999/move", Some(json!({"to": "other-x"}))).await.0, 404);
}
