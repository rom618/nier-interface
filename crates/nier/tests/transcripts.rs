mod common;
use nier::db::transcripts as tq;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

struct Fx {
    env: common::Env,
    root: PathBuf,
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
    general: (i64, i64),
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
    let general = topic(&env, "General", "general").await;
    sql(&env, "INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'legacy')", &[&alpha.0.to_string(), &format!("{r}/old/alpha-old")]).await;
    sql(&env, "INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'legacy')", &[&alpha.0.to_string(), &format!("{r}/issues/alpha")]).await;
    sql(&env, "INSERT INTO topic_folders (topic_id, path, kind) VALUES (?, ?, 'legacy')", &[&beta.0.to_string(), &format!("{r}/issues/beta")]).await;
    (Fx { env, root }, Ids { alpha, beta, general })
}

impl Fx {
    async fn scan(&self, dry_run: bool) -> Value {
        let (s, v) = self.env.call("POST", "/api/transcripts/scan", Some(json!({"dry_run": dry_run}))).await;
        assert_eq!(s, 200, "{v}");
        v
    }

    async fn row(&self, engine: &str, session: &str, agent: &str) -> tq::TranscriptRow {
        tq::find(&self.env.state.pool, engine, session, agent).await.unwrap().unwrap_or_else(|| panic!("no row for {session}/{agent}"))
    }

    async fn history(&self, thread: i64) -> Vec<Value> {
        let (s, v) = self.env.call("GET", &format!("/api/threads/{thread}/history"), None).await;
        assert_eq!(s, 200);
        v.as_array().unwrap().clone()
    }

    async fn events_of(&self, id: i64) -> Vec<Value> {
        let (s, v) = self.env.call("GET", &format!("/api/transcripts/{id}/events?limit=500"), None).await;
        assert_eq!(s, 200);
        v.as_array().unwrap().clone()
    }

    fn claude_file(&self, session: &str) -> PathBuf {
        self.env.state.config.claude_projects_dir.join("-fixture-projects").join(format!("{session}.jsonl"))
    }
}

fn sessions(h: &[Value]) -> Vec<&str> {
    h.iter().map(|e| e["session_id"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn uc_history_1_links_by_start_folder_also_after_the_folder_moved() {
    let (fx, ids) = fixture().await;
    let r = fx.root.to_string_lossy().to_string();
    sql(&fx.env, "UPDATE topics SET folder = ? WHERE id = ?", &[&format!("{r}/topics/{}", ids.alpha.0), &ids.alpha.0.to_string()]).await;
    fx.scan(false).await;
    let h = fx.history(ids.alpha.1).await;
    let names = sessions(&h);
    assert!(names.contains(&"c-alpha-1"), "{names:?}");
    assert!(names.contains(&"c-legacy"), "{names:?}");
    assert!(!names.contains(&"c-unsorted"));
    assert!(h.windows(2).all(|w| w[0]["started"].as_i64() <= w[1]["started"].as_i64()));
}

#[tokio::test]
async fn uc_history_2_start_cwd_decides_not_later_cds_and_subfolders_link() {
    let (fx, ids) = fixture().await;
    fx.scan(false).await;
    let names = sessions(&fx.history(ids.alpha.1).await).iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(names.contains(&"c-cd".to_string()));
    assert!(names.contains(&"c-alpha-sub".to_string()));
    let beta = fx.history(ids.beta.1).await;
    assert!(!sessions(&beta).contains(&"c-cd"));
    assert_eq!(fx.row("claude-code", "c-cd", "").await.topic_id, Some(ids.alpha.0));
}

#[tokio::test]
async fn uc_history_3_import_is_idempotent_incremental_and_waits_for_quiet_files() {
    let (fx, ids) = fixture().await;
    let first = fx.scan(false).await;
    assert!(first["imported_events"].as_i64().unwrap() > 0);
    let row = fx.row("claude-code", "c-alpha-1", "").await;
    let events = fx.events_of(row.id).await;
    let kinds: Vec<&str> = events.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["user_text", "assistant_text", "tool_call", "tool_result", "assistant_text"]);
    assert_eq!(events[0]["body"]["text"], "please look at the fixture c-alpha-1");
    assert_eq!(events[2]["body"]["name"], "Bash");
    let second = fx.scan(false).await;
    assert_eq!(second["imported_events"], 0);
    assert_eq!(fx.events_of(row.id).await.len(), 5);

    let path = fx.claude_file("c-alpha-1");
    let extra = json!({"type": "user", "uuid": "c-alpha-1-u9", "timestamp": "2026-11-20T10:30:00.000Z", "cwd": "x", "message": {"role": "user", "content": "a later question"}});
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!("{extra}\n{{\"type\":\"user\",\"uuid\":\"half"));
    std::fs::write(&path, text).unwrap();
    set_age(&path, 3600);
    let third = fx.scan(false).await;
    assert_eq!(third["imported_events"], 1);
    let after = fx.events_of(row.id).await;
    assert_eq!(after.len(), 6);
    assert_eq!(after[5]["body"]["text"], "a later question");

    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("\"}\n");
    std::fs::write(&path, text).unwrap();
    let recent = fx.scan(false).await;
    assert_eq!(recent["imported_events"], 0);
    assert_eq!(fx.events_of(row.id).await.len(), 6);
    set_age(&path, 3600);
    fx.scan(false).await;
    assert_eq!(fx.history(ids.alpha.1).await.iter().find(|e| e["session_id"] == "c-alpha-1").unwrap()["events"], 6);
}

#[tokio::test]
async fn uc_history_4_empty_aborted_and_keepalive_sessions_are_culled_not_imported() {
    let (fx, _) = fixture().await;
    let report = fx.scan(false).await;
    assert_eq!(report["culled"], json!({"empty": 1, "aborted": 1, "internal": 1, "mirror": 0}));
    for (session, reason) in [("c-empty", "empty"), ("c-aborted", "aborted"), ("c-keepalive", "internal")] {
        let row = fx.row("claude-code", session, "").await;
        assert_eq!((row.state.as_str(), row.cull_reason.as_deref(), row.topic_id), ("culled", Some(reason), None), "{session}");
        assert!(fx.events_of(row.id).await.is_empty());
        assert!(tq::culled_at(&fx.env.state.pool, row.id).await.unwrap().is_some(), "{session} has no culled_at");
    }
}

#[tokio::test]
async fn uc_history_4_a_culled_session_that_grows_is_judged_again() {
    let (fx, ids) = fixture().await;
    fx.scan(false).await;
    let path = fx.claude_file("c-aborted");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!("{}\n", json!({"type": "assistant", "uuid": "c-aborted-a1", "timestamp": "2026-11-23T10:05:00.000Z", "cwd": "x", "message": {"id": "m1", "role": "assistant", "content": [{"type": "text", "text": "sorry, here now"}]}})));
    std::fs::write(&path, text).unwrap();
    set_age(&path, 3600);
    fx.scan(false).await;
    let row = fx.row("claude-code", "c-aborted", "").await;
    assert_eq!((row.state.as_str(), row.topic_id), ("linked", Some(ids.alpha.0)));
    assert!(tq::culled_at(&fx.env.state.pool, row.id).await.unwrap().is_none());
    assert_eq!(fx.events_of(row.id).await.len(), 2);
}

async fn all_bodies(fx: &Fx) -> String {
    let rows: Vec<String> = sqlx::query_scalar("SELECT body_json FROM events").fetch_all(&fx.env.state.pool).await.unwrap();
    rows.join("\n")
}

#[tokio::test]
async fn uc_history_5_private_sessions_are_imported_with_redaction_and_a_missing_file_stops_the_scan() {
    let (fx, ids) = fixture().await;
    let report = fx.scan(false).await;
    assert!(report["redacted_events"].as_i64().unwrap() >= 1, "{report}");
    assert!(report.get("private").is_none());
    let row = fx.row("claude-code", "c-private", "").await;
    assert_eq!((row.state.as_str(), row.topic_id), ("linked", Some(ids.alpha.0)));
    assert!(sessions(&fx.history(ids.alpha.1).await).contains(&"c-private"));
    let events = fx.events_of(row.id).await;
    let texts: Vec<&str> = events.iter().filter_map(|e| e["body"]["text"].as_str()).collect();
    assert!(texts.contains(&"found it under [private] today"), "{texts:?}");
    assert!(texts.contains(&"please look at the fixture c-private"));
    let r = fx.root.to_string_lossy().to_string();
    assert!(!all_bodies(&fx).await.contains(&format!("{r}/private")));
    let (s, found) = fx.env.call("GET", "/api/search?q=vault", None).await;
    assert_eq!(s, 200);
    assert!(found.as_array().unwrap().is_empty());
    let (s, found) = fx.env.call("GET", "/api/search?q=found%20it", None).await;
    assert_eq!(s, 200);
    assert_eq!(found.as_array().unwrap().len(), 1);
    let sub = fx.row("claude-code", "c-private", "p1").await;
    assert_eq!((sub.state.as_str(), sub.parent_id), ("linked", Some(row.id)));

    let (fx2, _) = fixture().await;
    std::fs::remove_file(&fx2.env.state.config.private_paths_file).unwrap();
    let (s, v) = fx2.env.call("POST", "/api/transcripts/scan", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 409, "{v}");
    assert!(tq::all(&fx2.env.state.pool).await.unwrap().is_empty());
}

// The private path is not found in a tool input, where JSON doubles its backslashes.
#[cfg_attr(windows, ignore = "until step D2")]
#[tokio::test]
async fn uc_history_5_a_session_that_touches_a_private_path_later_imports_the_new_line_redacted() {
    let (fx, _) = fixture().await;
    fx.scan(false).await;
    let row = fx.row("claude-code", "c-alpha-1", "").await;
    assert_eq!(fx.events_of(row.id).await.len(), 5);
    let path = fx.claude_file("c-alpha-1");
    let r = fx.root.to_string_lossy().to_string();
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!("{}\n", json!({"type": "assistant", "uuid": "c-alpha-1-a8", "timestamp": "2026-11-20T11:00:00.000Z", "cwd": "x", "message": {"id": "m8", "role": "assistant", "content": [{"type": "text", "text": format!("saved to {r}/private/x.")}, {"type": "tool_use", "id": "t8", "name": "Bash", "input": {"command": format!("ls {r}/private")}}]}})));
    std::fs::write(&path, text).unwrap();
    set_age(&path, 3600);
    let report = fx.scan(false).await;
    assert_eq!(report["redacted_events"], 2);
    let row = fx.row("claude-code", "c-alpha-1", "").await;
    assert_eq!(row.state, "linked");
    let events = fx.events_of(row.id).await;
    assert_eq!(events.len(), 7);
    assert_eq!(events[5]["body"]["text"], "saved to [private]");
    assert_eq!(events[6]["body"]["input"], "[private]");
    assert_eq!(events[6]["body"]["name"], "Bash");
}

#[tokio::test]
async fn uc_history_5_an_old_private_row_is_classified_again_and_imported_from_the_start() {
    let (fx, ids) = fixture().await;
    fx.scan(false).await;
    let row = fx.row("claude-code", "c-alpha-1", "").await;
    sql(&fx.env, "UPDATE transcripts SET state = 'private', topic_id = NULL, thread_id = NULL, first_user = NULL, title = NULL, imported_offset = 0 WHERE id = ?", &[&row.id.to_string()]).await;
    tq::advance_offset(&fx.env.state.pool, row.id, 77).await.unwrap();
    sqlx::query("DELETE FROM events WHERE transcript_id = ?").bind(row.id).execute(&fx.env.state.pool).await.unwrap();
    let report = fx.scan(false).await;
    assert!(report["imported_events"].as_i64().unwrap() >= 5);
    let again = fx.row("claude-code", "c-alpha-1", "").await;
    assert_eq!((again.state.as_str(), again.topic_id), ("linked", Some(ids.alpha.0)));
    assert!(again.first_user.is_some() && again.title.is_some());
    assert_eq!(fx.events_of(row.id).await.len(), 5);
}

#[tokio::test]
async fn uc_history_5_live_worker_events_are_redacted_and_the_engine_still_gets_the_raw_text() {
    let env = common::env().await;
    let r = env.dir.path().to_string_lossy().to_string();
    std::fs::write(&env.state.config.private_paths_file, format!("{r}/live-private\n")).unwrap();
    let t = env.new_thread("job").await;
    let text = format!("check {r}/live-private/a.txt please");
    let (s, _) = env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": text}))).await;
    assert_eq!(s, 200);
    let events = env.wait_events(t, 2).await;
    assert_eq!(events[0]["body"]["text"], "check [private] please");
    assert_eq!(events[1]["body"]["text"], "echo: check [private] please");
    assert!(env.engine.sent("nier-1").contains(&text));
    let (s, hits) = env.call("GET", "/api/search?q=live-private", None).await;
    assert_eq!(s, 200);
    assert!(hits.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn uc_history_6_pi_codex_and_subagents_link_by_cwd_and_parent() {
    let (fx, ids) = fixture().await;
    fx.scan(false).await;
    let alpha = fx.history(ids.alpha.1).await;
    let alpha_names = sessions(&alpha);
    assert!(alpha_names.contains(&"pi-alpha-1") && alpha_names.contains(&"cx-alpha-2"), "{alpha_names:?}");
    assert!(sessions(&fx.history(ids.beta.1).await).contains(&"cx-beta-1"));
    let pi = fx.row("pi", "pi-alpha-1", "").await;
    let kinds: Vec<String> = fx.events_of(pi.id).await.iter().map(|e| e["kind"].as_str().unwrap().to_string()).collect();
    assert_eq!(kinds, ["user_text", "assistant_text", "tool_call", "tool_result", "assistant_text"]);
    let cx = fx.row("codex", "cx-beta-1", "").await;
    let cx_events = fx.events_of(cx.id).await;
    let cx_kinds: Vec<&str> = cx_events.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(cx_kinds, ["user_text", "tool_call", "tool_result", "assistant_text"]);
    assert_eq!(cx_events[0]["body"]["text"], "codex question for cx-beta-1");
    assert_eq!(cx_events[2]["body"]["content"], "listing");
    let parent = fx.row("claude-code", "c-alpha-1", "").await;
    let sub = fx.row("claude-code", "c-alpha-1", "s1").await;
    assert_eq!((sub.parent_id, sub.state.as_str(), sub.topic_id, sub.thread_id), (Some(parent.id), "linked", parent.topic_id, parent.thread_id));
    assert!(!alpha_names.iter().any(|n| *n == "s1"));
    assert_eq!(fx.events_of(sub.id).await.len(), 2);
}

#[tokio::test]
async fn uc_history_7_live_route_never_returns_imported_events_but_search_finds_them() {
    let (fx, ids) = fixture().await;
    fx.scan(false).await;
    assert!(fx.env.events(ids.alpha.1).await.is_empty());
    assert!(fx.env.events(ids.beta.1).await.is_empty());
    let (s, hits) = fx.env.call("GET", "/api/search?q=codex%20answer", None).await;
    assert_eq!(s, 200);
    let threads: Vec<i64> = hits.as_array().unwrap().iter().map(|h| h["thread_id"].as_i64().unwrap()).collect();
    assert_eq!(threads.len(), 2);
    assert!(threads.contains(&ids.beta.1) && threads.contains(&ids.alpha.1));
    let (_, topics) = fx.env.call("GET", "/api/topics", None).await;
    let beta = topics.as_array().unwrap().iter().find(|t| t["id"] == ids.beta.0).unwrap();
    assert!(beta["last_line"].is_null());
}

#[tokio::test]
async fn uc_history_9_job_folders_are_marked_and_never_read() {
    let (fx, _) = fixture().await;
    let report = fx.scan(false).await;
    assert_eq!(report["job"], 1);
    let row = fx.row("claude-code", "c-job", "").await;
    assert_eq!((row.state.as_str(), row.topic_id), ("job", None));
    assert!(fx.events_of(row.id).await.is_empty());
}

#[tokio::test]
async fn uc_history_10_unmatched_sessions_stay_unsorted_and_the_legacy_folder_means_general() {
    let (fx, ids) = fixture().await;
    let report = fx.scan(false).await;
    assert_eq!(report["unsorted_groups"], 1);
    let row = fx.row("claude-code", "c-unsorted", "").await;
    assert_eq!((row.state.as_str(), row.topic_id, row.start_cwd.is_some()), ("unsorted", None, true));
    let general = fx.row("claude-code", "c-general", "").await;
    assert_eq!((general.state.as_str(), general.topic_id, general.thread_id), ("linked", Some(ids.general.0), Some(ids.general.1)));
    let groups = tq::groups_unsorted(&fx.env.state.pool).await.unwrap();
    assert_eq!(groups.len(), 1);
}

#[tokio::test]
async fn dry_run_changes_nothing_and_reports_the_same_sorting() {
    let (fx, _) = fixture().await;
    let dry = fx.scan(true).await;
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["imported_events"], 0);
    assert!(tq::all(&fx.env.state.pool).await.unwrap().is_empty());
    let real = fx.scan(false).await;
    for key in ["found", "linked", "job", "unsorted_groups"] {
        assert_eq!(dry[key], real[key], "{key}");
    }
    assert_eq!(dry["culled"], real["culled"]);
    assert_eq!(real["found"], 16);
}

#[tokio::test]
async fn default_scan_without_body_is_a_dry_run() {
    let (fx, _) = fixture().await;
    let (s, v) = fx.env.call("POST", "/api/transcripts/scan", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["dry_run"], true);
    assert!(tq::all(&fx.env.state.pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn nier_sessions_have_a_row_and_are_never_imported() {
    let (fx, ids) = fixture().await;
    let t = fx.env.new_thread("nierjob").await;
    fx.env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    fx.env.wait_events(t, 2).await;
    let session = "session-nier-1";
    let row = fx.row("claude-code", session, "").await;
    assert_eq!((row.origin.as_str(), row.state.as_str(), row.thread_id), ("nier", "linked", Some(t)));
    let dir = fx.env.state.config.claude_projects_dir.join("-nier");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{session}.jsonl"));
    let r = fx.root.to_string_lossy().to_string();
    let lines: Vec<String> = [
        json!({"type": "user", "uuid": "n-u1", "timestamp": "2026-11-30T10:00:00.000Z", "cwd": format!("{r}/issues/nierjob"), "message": {"role": "user", "content": "hi"}}),
        json!({"type": "assistant", "uuid": "n-a1", "timestamp": "2026-11-30T10:00:01.000Z", "cwd": format!("{r}/issues/nierjob"), "message": {"id": "m", "role": "assistant", "content": [{"type": "text", "text": "hello from nier"}]}}),
    ]
    .iter()
    .map(|l| l.to_string())
    .collect();
    std::fs::write(&file, lines.join("\n") + "\n").unwrap();
    set_age(&file, 3600);
    let before = fx.env.events(t).await.len();
    fx.scan(false).await;
    let after = fx.row("claude-code", session, "").await;
    assert_eq!((after.origin.as_str(), after.path.as_str()), ("nier", file.to_str().unwrap()));
    assert_eq!(fx.env.events(t).await.len(), before);
    assert!(fx.events_of(after.id).await.is_empty());
    let alpha_h = fx.history(ids.alpha.1).await;
    assert!(!sessions(&alpha_h).contains(&session));
    assert!(fx.history(t).await.is_empty());
}

#[tokio::test]
async fn uc_history_11_nier_sessions_are_not_listed_in_history() {
    let (fx, ids) = fixture().await;
    fx.scan(false).await;
    let before = sessions(&fx.history(ids.alpha.1).await).len();
    assert!(before > 0);
    tq::upsert_nier(&fx.env.state.pool, "claude-code", "session-nier-x", ids.alpha.0, ids.alpha.1, "/x", 1).await.unwrap();
    let h = fx.history(ids.alpha.1).await;
    assert_eq!(h.len(), before);
    assert!(!sessions(&h).contains(&"session-nier-x"));
    assert!(h.iter().all(|e| e["origin"] == "terminal"));
}

#[tokio::test]
async fn subagents_route_uses_the_transcript_rows_path() {
    let env = common::env().await;
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let elsewhere = env.dir.path().join("odd-place/session-nier-1");
    let sub = elsewhere.join("subagents");
    std::fs::create_dir_all(&sub).unwrap();
    let line = json!({"type": "user", "uuid": "u1", "timestamp": "2026-11-30T10:00:00.000Z", "message": {"content": "scan the repo"}});
    std::fs::write(sub.join("agent-qq1.jsonl"), format!("{line}\n")).unwrap();
    sqlx::query("UPDATE transcripts SET path = ? WHERE session_id = 'session-nier-1'").bind(env.dir.path().join("odd-place/session-nier-1.jsonl").to_string_lossy().to_string()).execute(&env.state.pool).await.unwrap();
    let (s, list) = env.call("GET", &format!("/api/threads/{t}/subagents"), None).await;
    assert_eq!(s, 200);
    assert_eq!(list[0]["id"], format!("{t}-qq1"));
}

#[tokio::test]
async fn history_and_events_answer_404_for_unknown_ids() {
    let env = common::env().await;
    assert_eq!(env.call("GET", "/api/threads/999/history", None).await.0, 404);
    assert_eq!(env.call("GET", "/api/transcripts/999/events", None).await.0, 404);
}

#[tokio::test]
async fn sort_moves_follow_transcripts() {
    let (fx, ids) = fixture().await;
    fx.scan(false).await;
    let row = fx.row("claude-code", "c-alpha-1", "").await;
    nier::db::sort::move_threads(&fx.env.state.pool, ids.alpha.0, ids.beta.0).await.unwrap();
    assert_eq!(fx.row("claude-code", "c-alpha-1", "").await.topic_id, Some(ids.beta.0));
    nier::db::sort::merge_threads(&fx.env.state.pool, &[ids.alpha.1], ids.general.1, ids.general.0).await.unwrap();
    let moved = fx.row("claude-code", "c-alpha-1", "").await;
    assert_eq!((moved.id, moved.topic_id, moved.thread_id), (row.id, Some(ids.general.0), Some(ids.general.1)));
}

#[tokio::test]
async fn scan_of_unchanged_sessions_commits_in_batches() {
    let env = common::env().await;
    std::fs::write(&env.state.config.private_paths_file, "# private\n").unwrap();
    let t = env.new_thread("bulk").await;
    let topic_id: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(t).fetch_one(&env.state.pool).await.unwrap();
    let dir = env.state.config.claude_projects_dir.join("-bulk");
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..400 {
        let session = format!("bulk-{i}");
        tq::upsert_nier(&env.state.pool, "claude-code", &session, topic_id, t, "/w", 1).await.unwrap();
        let file = dir.join(format!("{session}.jsonl"));
        std::fs::write(&file, format!("{}\n", json!({"type": "user", "uuid": format!("u{i}"), "cwd": "/w", "message": {"content": "x"}}))).unwrap();
        set_age(&file, 3600);
    }
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&env.state.pool).await.unwrap();
    let mut reader = env.state.pool.acquire().await.unwrap();
    sqlx::query("BEGIN").execute(&mut *reader).await.unwrap();
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM transcripts").fetch_one(&mut *reader).await.unwrap();
    nier::services::transcripts::scan(&env.state, false).await.unwrap();
    let (_, log, _): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(PASSIVE)").fetch_one(&env.state.pool).await.unwrap();
    sqlx::query("ROLLBACK").execute(&mut *reader).await.unwrap();
    drop(reader);
    assert!(log < 50, "wal frames after scan: {log}");
    for i in 0..400 {
        let row = tq::find(&env.state.pool, "claude-code", &format!("bulk-{i}"), "").await.unwrap().unwrap();
        assert!(row.scanned > 1 && row.bytes > 0 && row.path.ends_with(&format!("bulk-{i}.jsonl")), "row {i}: {row:?}");
    }
}

#[tokio::test]
async fn scan_skips_an_unchanged_subagent_and_rewrites_it_when_the_file_grows() {
    let (fx, _) = fixture().await;
    fx.scan(false).await;
    let sub = fx.row("claude-code", "c-alpha-1", "s1").await;
    sql(&fx.env, "UPDATE transcripts SET first_user = 'kept', scanned = 1 WHERE id = ?", &[&sub.id.to_string()]).await;
    fx.scan(false).await;
    let again = fx.row("claude-code", "c-alpha-1", "s1").await;
    assert_eq!(again.first_user.as_deref(), Some("kept"));
    assert!(again.scanned > 1, "scanned was not advanced: {}", again.scanned);
    assert_eq!((again.id, again.state.as_str(), again.topic_id, again.thread_id, again.bytes), (sub.id, "linked", sub.topic_id, sub.thread_id, sub.bytes));

    let path = PathBuf::from(&sub.path);
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!("{}\n", json!({"type": "user", "uuid": "c-alpha-1-u9", "timestamp": "2026-11-20T10:02:00.000Z", "cwd": "x", "message": {"role": "user", "content": "one more"}})));
    std::fs::write(&path, &text).unwrap();
    set_age(&path, 3600);
    fx.scan(false).await;
    let grown = fx.row("claude-code", "c-alpha-1", "s1").await;
    assert_eq!(grown.first_user, None);
    assert_eq!(grown.bytes, text.len() as i64);
}

#[tokio::test]
async fn scan_rewrites_an_unchanged_subagent_when_its_parent_moved() {
    let (fx, ids) = fixture().await;
    fx.scan(false).await;
    let parent = fx.row("claude-code", "c-alpha-1", "").await;
    let sub = fx.row("claude-code", "c-alpha-1", "s1").await;
    sql(&fx.env, "UPDATE transcripts SET first_user = 'kept', state = 'unsorted', topic_id = NULL, thread_id = NULL WHERE id = ?", &[&sub.id.to_string()]).await;
    fx.scan(false).await;
    let fixed = fx.row("claude-code", "c-alpha-1", "s1").await;
    assert_eq!((fixed.state.as_str(), fixed.topic_id, fixed.thread_id), ("linked", parent.topic_id, parent.thread_id));
    assert_eq!(parent.topic_id, Some(ids.alpha.0));
    assert_eq!(fixed.first_user, None);
}
