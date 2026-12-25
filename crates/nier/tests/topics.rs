mod common;
use serde_json::json;

#[tokio::test]
async fn create_list_and_conflict() {
    let env = common::env().await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "Dotfiles", "kind": "area"}))).await;
    assert_eq!(s, 200);
    assert_eq!(t["name"], "Dotfiles");
    assert_eq!(t["threads"].as_array().unwrap().len(), 1);
    let id = t["id"].as_i64().unwrap();
    assert_eq!(t["folder"], env.state.config.topics_dir.join(id.to_string()).to_string_lossy().as_ref());
    for d in ["in", "out", "pending", "handoffs"] {
        assert!(env.state.config.topics_dir.join(id.to_string()).join(d).is_dir(), "{d}");
    }
    for d in ["work", "tmp", "out"] {
        assert!(env.state.config.scratch_dir.join(id.to_string()).join(d).is_dir(), "scratch {d}");
    }
    assert!(!env.state.config.topics_dir.join(id.to_string()).join("work").exists());
    assert!(!env.state.config.topics_dir.join("dotfiles").exists());
    let folders = nier::db::topics::folders_of(&env.state.pool, id).await.unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!((folders[0].kind.as_str(), folders[0].path.as_str()), ("current", t["folder"].as_str().unwrap()));
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "Dotfiles", "kind": "task"}))).await;
    assert_eq!(s, 409);
    let (s, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(s, 200);
    assert_eq!(list.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn parent_topic_adds_a_thread() {
    let env = common::env().await;
    let (_, area) = env.call("POST", "/api/topics", Some(json!({"name": "nas", "kind": "area"}))).await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "disk", "kind": "task", "parent_topic": area["id"]}))).await;
    assert_eq!(s, 200);
    assert_eq!(t["threads"].as_array().unwrap().len(), 2);
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "disk", "kind": "task", "parent_topic": area["id"]}))).await;
    assert_eq!(s, 409);
    let (_, task) = env.call("POST", "/api/topics", Some(json!({"name": "t1", "kind": "task"}))).await;
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "x", "kind": "task", "parent_topic": task["id"]}))).await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn import_makes_task_topics_once() {
    let env = common::env().await;
    for name in ["alpha", "beta", "_unfiled"] {
        std::fs::create_dir_all(env.state.config.legacy_issues_dir.clone().unwrap().join(name)).unwrap();
    }
    std::fs::write(env.state.config.legacy_issues_dir.clone().unwrap().join("loose.txt"), "x").unwrap();
    assert_eq!(nier::services::migrate::import_folders(&env.state).await.unwrap(), 3);
    assert_eq!(nier::services::migrate::import_folders(&env.state).await.unwrap(), 0);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert!(list.iter().all(|t| t["kind"] == "task" && t["threads"].as_array().unwrap().len() == 1));
    assert!(env.state.config.legacy_issues_dir.clone().unwrap().join("alpha").is_dir());
}

#[tokio::test]
async fn pause_done_resume() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let tid = t["threads"][0]["id"].as_i64().unwrap();
    let (s, th) = env.call("POST", &format!("/api/threads/{tid}/pause"), None).await;
    assert_eq!(s, 200);
    assert_eq!(th["state"], "paused");
    let (_, th) = env.call("POST", &format!("/api/threads/{tid}/done"), None).await;
    assert_eq!(th["state"], "done");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["state"], "done");
    let (_, th) = env.call("POST", &format!("/api/threads/{tid}/resume"), None).await;
    assert_eq!(th["state"], "active");
    let (s, _) = env.call("POST", "/api/threads/999/done", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn archive_and_unarchive() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "old", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/topics/{id}/archive"), None).await;
    assert_eq!(s, 200);
    assert_eq!(v["state"], "archived");
    let (_, v) = env.call("POST", &format!("/api/topics/{id}/unarchive"), None).await;
    assert_eq!(v["state"], "active");
    let (s, _) = env.call("POST", "/api/topics/999/archive", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn rename_keeps_the_folder() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "before", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    nier::db::topics::rename(&env.state.pool, id, "after", nier::db::now_ms()).await.unwrap();
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!((list[0]["name"].as_str(), list[0]["folder"].as_str()), (Some("after"), t["folder"].as_str()));
    assert!(std::path::Path::new(t["folder"].as_str().unwrap()).join("out").is_dir());
}

#[tokio::test]
async fn ids_never_collide_for_folders() {
    let env = common::env().await;
    let mut folders = std::collections::HashSet::new();
    for n in 0..5 {
        let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": format!("t{n}"), "kind": "task"}))).await;
        assert!(folders.insert(t["folder"].as_str().unwrap().to_string()));
    }
}

#[tokio::test]
async fn folder_history_and_longest_prefix_lookup() {
    let env = common::env().await;
    let (_, a) = env.call("POST", "/api/topics", Some(json!({"name": "a", "kind": "task"}))).await;
    let (_, b) = env.call("POST", "/api/topics", Some(json!({"name": "b", "kind": "task"}))).await;
    let (ida, idb) = (a["id"].as_i64().unwrap(), b["id"].as_i64().unwrap());
    let pool = &env.state.pool;
    let moved = nier::db::now_ms();
    nier::db::topics::insert_folder(pool, ida, "/old/issues/a", "legacy", Some(moved)).await.unwrap();
    nier::db::topics::insert_folder(pool, idb, "/old/issues/a/sub", "legacy", Some(moved)).await.unwrap();
    let hit = |p: &str| {
        let p = p.to_string();
        async move { nier::db::topics::topic_by_folder_prefix(pool, &p).await.unwrap().map(|t| t.id) }
    };
    assert_eq!(hit("/old/issues/a").await, Some(ida));
    assert_eq!(hit("/old/issues/a/x/y").await, Some(ida));
    assert_eq!(hit("/old/issues/a/sub/deep").await, Some(idb));
    assert_eq!(hit("/old/issues/ab").await, None);
    assert_eq!(hit("/old/issues").await, None);
    let new = env.state.config.topics_dir.join("moved-a").to_string_lossy().into_owned();
    nier::db::topics::set_folder(pool, ida, &new, moved + 1).await.unwrap();
    assert_eq!(hit(&format!("{new}/work")).await, Some(ida));
    assert_eq!(hit("/old/issues/a/z").await, Some(ida));
    let rows = nier::db::topics::folders_of(pool, ida).await.unwrap();
    let kinds: Vec<(&str, &str)> = rows.iter().map(|r| (r.path.as_str(), r.kind.as_str())).collect();
    assert_eq!(kinds.iter().filter(|(_, k)| *k == "current").count(), 1);
    assert!(kinds.contains(&(new.as_str(), "current")) && kinds.contains(&("/old/issues/a", "legacy")));
    assert_eq!(nier::db::topics::get_topic(pool, ida).await.unwrap().unwrap().folder, new);
}

#[tokio::test]
async fn view_counts_items_and_activity() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "busy", "kind": "task"}))).await;
    assert_eq!((t["open_items"].as_i64(), t["blocking_items"].as_i64(), t["needs_you"].as_bool(), t["started"].as_bool()), (Some(0), Some(0), Some(false), Some(false)));
    assert!(t["last_activity"].is_null());
    let id = t["id"].as_i64().unwrap();
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let item = |blocking: bool, text: &str| nier::db::items::NewItem { kind: "later".into(), text: text.into(), short: text.into(), topic_id: Some(id), blocking, allow_other: true, ..Default::default() };
    nier::services::items::create(&env.state, item(false, "fresh")).await.unwrap();
    let (_, v) = env.call("GET", "/api/topics", None).await;
    assert_eq!((v[0]["open_items"].as_i64(), v[0]["blocking_items"].as_i64(), v[0]["needs_you"].as_bool()), (Some(1), Some(0), Some(false)));
    nier::services::items::create(&env.state, item(true, "urgent")).await.unwrap();
    let (_, v) = env.call("GET", "/api/topics", None).await;
    assert_eq!((v[0]["open_items"].as_i64(), v[0]["blocking_items"].as_i64(), v[0]["needs_you"].as_bool()), (Some(2), Some(1), Some(true)));
    nier::services::conversation::append(&env.state, nier::services::conversation::Append { thread_id: thread, kind: "user_text", role: "user", body: json!({"text": "hi"}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    let (_, v) = env.call("GET", "/api/topics", None).await;
    assert_eq!(v[0]["started"], true);
    assert!(v[0]["last_activity"].as_i64().unwrap() > 0);
}

#[tokio::test]
async fn view_carries_scratch_and_home_for_file_links() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "links", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    assert!(std::path::Path::new(t["scratch"].as_str().unwrap()).ends_with(id.to_string()));
    assert!(!t["home"].as_str().unwrap().is_empty());
}

#[tokio::test]
async fn old_non_blocking_item_without_activity_since_needs_you() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "stale", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let old = nier::db::now_ms() - 4 * 24 * 3600 * 1000;
    let row = nier::db::items::insert(&env.state.pool, &nier::db::items::NewItem { kind: "later".into(), text: "old".into(), short: "old".into(), topic_id: Some(id), allow_other: true, ..Default::default() }, old).await.unwrap();
    let (_, v) = env.call("GET", "/api/topics", None).await;
    assert_eq!(v[0]["needs_you"], true, "{row:?}");
    nier::services::conversation::append(&env.state, nier::services::conversation::Append { thread_id: thread, kind: "user_text", role: "user", body: json!({"text": "later activity"}), internal: false, source_uuid: None, ts: None }).await.unwrap();
    let (_, v) = env.call("GET", "/api/topics", None).await;
    assert_eq!(v[0]["needs_you"], false);
}

#[tokio::test]
async fn patch_sets_info_and_validates() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "info", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let docs_name = env.state.config.docs_repos[0].file_name().unwrap().to_string_lossy().into_owned();
    let page = format!("{docs_name}/topics/info.md");
    let (s, v) = env.call("PATCH", &format!("/api/topics/{id}"), Some(json!({"goal": " ship it ", "notes": "# Notes\nbody", "doc_page": page}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["goal"].as_str(), v["notes"].as_str(), v["doc_page"].as_str()), (Some("ship it"), Some("# Notes\nbody"), Some(page.as_str())));
    let (_, v) = env.call("PATCH", &format!("/api/topics/{id}"), Some(json!({"goal": "other"}))).await;
    assert_eq!((v["goal"].as_str(), v["doc_page"].as_str()), (Some("other"), Some(page.as_str())));
    let (_, v) = env.call("PATCH", &format!("/api/topics/{id}"), Some(json!({"notes": ""}))).await;
    assert!(v["notes"].is_null());
    for body in [json!({"goal": "x".repeat(301)}), json!({"goal": "a\nb"}), json!({"notes": "n".repeat(20 * 1024 + 1)}), json!({"doc_page": "nope/topics/x.md"}), json!({"doc_page": format!("{docs_name}/topics/x.txt")})] {
        let (s, _) = env.call("PATCH", &format!("/api/topics/{id}"), Some(body.clone())).await;
        assert_eq!(s, 400, "{body}");
    }
    let (s, _) = env.call("PATCH", "/api/topics/999", Some(json!({"goal": "x"}))).await;
    assert_eq!(s, 404);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert_eq!(list[0]["goal"], "other");
}

#[tokio::test]
async fn bootstrap_of_a_started_worker_carries_the_topic_block() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "blocky", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("PATCH", &format!("/api/topics/{id}"), Some(json!({"goal": "reach the goal", "notes": "remember the milk"}))).await;
    for n in 0..12 {
        nier::services::items::create(&env.state, nier::db::items::NewItem { kind: "later".into(), text: format!("todo number {n}"), short: format!("todo number {n}"), topic_id: Some(id), allow_other: true, ..Default::default() }).await.unwrap();
    }
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hello"}))).await;
    env.wait_events(thread, 2).await;
    let boot = env.engine.sent("nier-1")[0].clone();
    assert!(boot.contains(&format!("## Topic\nblocky (id {id})")) && boot.contains("Goal: reach the goal") && boot.contains("remember the milk"));
    assert!(boot.contains("12 in all, first 10") && boot.contains("todo number 9") && !boot.contains("todo number 10"));
    let (folder, scratch) = (t["folder"].as_str().unwrap(), env.state.config.scratch_dir.join(id.to_string()).display().to_string());
    // Windows names folders with `\`; the paths inside commands keep `/`.
    let sep = std::path::MAIN_SEPARATOR;
    assert!(boot.contains(&format!("Never write into {folder}{sep}in{sep}")) && boot.contains(&format!("{scratch}{sep}work{sep}")) && boot.contains(&format!("{scratch}{sep}out{sep}")) && boot.contains(&format!("{scratch}{sep}tmp{sep} (deleted after 30 days)")));
    let repos = env.state.config.repos_dir.display().to_string();
    let scratch_cmd = scratch.replace('\\', "/");
    assert!(boot.contains(&format!("{repos}{sep}<name>; never work in it")) && boot.contains("switch --detach") && boot.contains(&format!("worktree add --no-track -b <new-branch> {scratch_cmd}/work/<dir> origin/HEAD")) && boot.contains(&format!("worktree add {scratch_cmd}/work/<dir> <branch>")));
}

#[tokio::test]
async fn bootstrap_starts_from_the_latest_terminal_session_and_skips_an_older_handoff() {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "termy", "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    let folder = std::path::PathBuf::from(t["folder"].as_str().unwrap());
    let hd = nier::services::bootstrap::thread_handoff_dir(&folder, thread);
    std::fs::create_dir_all(&hd).unwrap();
    std::fs::write(hd.join("handoff-1.md"), "old handoff from november 8").unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_000_000);
    std::fs::File::options().write(true).open(hd.join("handoff-1.md")).unwrap().set_modified(old).unwrap();
    let pool = &env.state.pool;
    sqlx::query("INSERT INTO transcripts (id, engine, session_id, path, origin, state, topic_id, thread_id, started, ended, scanned) VALUES (50, 'claude-code', 's1', '/x', 'terminal', 'linked', ?1, ?2, 1000, 5000, 1), (51, 'claude-code', 's2', '/y', 'terminal', 'linked', ?1, ?2, 6000, 9_000_000, 1)").bind(id).bind(thread).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO events (thread_id, seq, ts, kind, role, body_json, transcript_id) VALUES (?1, 1, 2000, 'user_text', 'user', '{\"text\":\"from the older session\"}', 50), (?1, 2, 7000, 'user_text', 'user', '{\"text\":\"where the skills work stopped\"}', 51), (?1, 3, 8000, 'assistant_text', 'assistant', '{\"text\":\"debt table written\"}', 51)").bind(thread).execute(pool).await.unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "where were we?"}))).await;
    env.wait_events(thread, 2).await;
    let boot = env.engine.sent("nier-1")[0].clone();
    assert!(boot.contains("where the skills work stopped") && boot.contains("debt table written"), "{boot}");
    assert!(!boot.contains("from the older session") && !boot.contains("old handoff from november 8"), "{boot}");
}

#[tokio::test]
async fn migration_0008_backfills_current_folders_on_a_real_shaped_db() {
    use sqlx::Executor;
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let (before, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| p.file_name().unwrap().to_string_lossy().as_ref() < "0008");
    for f in &before {
        pool.execute(sqlx::raw_sql(sqlx::AssertSqlSafe(std::fs::read_to_string(f).unwrap()))).await.unwrap();
    }
    pool.execute("INSERT INTO topics (name, kind, folder, created, updated) VALUES ('one', 'task', '/home/x/claude/issues/one', 1, 1), ('two', 'area', '/home/x/claude/issues/two', 2, 2)").await.unwrap();
    pool.execute("INSERT INTO threads (topic_id, title, created) VALUES (1, 'one', 1)").await.unwrap();
    let m8 = rest.iter().find(|p| p.file_name().unwrap().to_string_lossy().starts_with("0008")).unwrap();
    pool.execute(sqlx::raw_sql(sqlx::AssertSqlSafe(std::fs::read_to_string(m8).unwrap()))).await.unwrap();
    let rows: Vec<(i64, String, String)> = sqlx::query_as("SELECT topic_id, path, kind FROM topic_folders ORDER BY topic_id").fetch_all(&pool).await.unwrap();
    assert_eq!(rows, vec![(1, "/home/x/claude/issues/one".to_string(), "current".to_string()), (2, "/home/x/claude/issues/two".to_string(), "current".to_string())]);
    let (goal, private): (Option<String>, i64) = sqlx::query_as("SELECT goal, private FROM topics WHERE id = 1").fetch_one(&pool).await.unwrap();
    assert_eq!((goal, private), (None, 0));
}

#[tokio::test]
async fn a_topic_created_on_agy_has_it_as_default_and_for_its_first_thread() {
    let env = common::env().await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "agy-topic", "kind": "task", "engine": "agy"}))).await;
    assert_eq!(s, 200, "{t}");
    assert_eq!(t["default_engine"], "agy");
    assert_eq!(t["threads"][0]["engine"], "agy");
    let (_, plain) = env.call("POST", "/api/topics", Some(json!({"name": "plain", "kind": "task"}))).await;
    assert_eq!((plain["default_engine"].as_str(), plain["threads"][0]["engine"].as_str()), (Some("claude-code"), Some("claude-code")));
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let found = list.as_array().unwrap().iter().find(|x| x["name"] == "agy-topic").unwrap();
    assert_eq!(found["default_engine"], "agy");
}

#[tokio::test]
async fn a_new_thread_takes_the_topic_default_unless_it_names_an_engine() {
    let env = common::env().await;
    let (_, area) = env.call("POST", "/api/topics", Some(json!({"name": "nas", "kind": "area", "engine": "pi"}))).await;
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "disk", "kind": "task", "parent_topic": area["id"]}))).await;
    assert_eq!(s, 200, "{t}");
    assert_eq!(t["threads"][1]["engine"], "pi");
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": "net", "kind": "task", "parent_topic": area["id"], "engine": "codex"}))).await;
    assert_eq!(s, 200, "{t}");
    assert_eq!(t["threads"][2]["engine"], "codex");
    assert_eq!(t["default_engine"], "pi");
}

#[tokio::test]
async fn an_unknown_engine_at_creation_is_400_and_creates_nothing() {
    let env = common::env().await;
    let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": "x", "kind": "task", "engine": "gemini"}))).await;
    assert_eq!(s, 400);
    assert!(v["error"].as_str().unwrap_or_default().contains("unknown engine gemini"), "{v}");
    let (_, list) = env.call("GET", "/api/topics", None).await;
    assert!(list.as_array().unwrap().iter().all(|t| t["name"] != "x"));
    let (_, area) = env.call("POST", "/api/topics", Some(json!({"name": "a", "kind": "area"}))).await;
    let (s, _) = env.call("POST", "/api/topics", Some(json!({"name": "t", "kind": "task", "parent_topic": area["id"], "engine": "nope"}))).await;
    assert_eq!(s, 400);
    let (_, list) = env.call("GET", "/api/topics", None).await;
    let a = list.as_array().unwrap().iter().find(|t| t["name"] == "a").unwrap();
    assert_eq!(a["threads"].as_array().unwrap().len(), 1);
}
