use nier::config::Config;
use nier::db;
use nier::engine::claude_code::transcript::project_dir_name;
use nier::error::ServiceError;
use nier::services::topic_export::{self, ExportOpts};
use nier::services::topic_import::{self, ImportOpts};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn config(dir: &Path) -> Config {
    let mut c = Config::for_dir(dir);
    c.http_addr = "127.0.0.1:1".into();
    c
}

async fn exec(pool: &SqlitePool, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_string())).execute(pool).await.unwrap();
}

async fn count(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string())).fetch_one(pool).await.unwrap()
}

struct Source {
    dir: tempfile::TempDir,
    cfg: Config,
    pool: SqlitePool,
}

fn json_text(path: &Path) -> String {
    serde_json::to_string(&path.to_string_lossy()).unwrap()
}

async fn source() -> Source {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path());
    let pool = db::connect(&cfg.db_path).await.unwrap();
    let t1 = cfg.topics_dir.join("1");
    let t2 = cfg.topics_dir.join("2");
    let proj1 = cfg.claude_projects_dir.join(project_dir_name(&t1));
    let proj2 = cfg.claude_projects_dir.join(project_dir_name(&t2));
    for sql in [
        format!("INSERT INTO topics (id, name, kind, state, folder, created, updated, goal) VALUES (1, 'alpha', 'task', 'active', '{}', 100, 200, 'move it')", t1.display()),
        format!("INSERT INTO topics (id, name, kind, state, folder, created, updated) VALUES (2, 'other', 'task', 'active', '{}', 101, 201)", t2.display()),
        "INSERT INTO topics (id, name, kind, state, folder, created, updated, moved_to_thread) VALUES (3, 'beta-skins', 'task', 'archived', '/gone', 102, 202, NULL)".to_string(),
        "INSERT INTO threads (id, topic_id, parent_thread_id, title, depth, created, engine) VALUES (10, 1, NULL, 'Main', 0, 100, 'claude-code'), (11, 1, 10, 'Child', 1, 101, 'claude-code'), (20, 2, NULL, 'Other main', 0, 100, 'claude-code'), (30, 3, NULL, 'Gacha', 0, 100, 'claude-code')".to_string(),
        "UPDATE topics SET moved_to_thread = 10 WHERE id = 3".to_string(),
        format!("INSERT INTO transcripts (id, engine, session_id, agent_id, parent_id, path, start_cwd, origin, state, topic_id, thread_id, started, scanned) VALUES (5, 'claude-code', 'sess1', '', NULL, '{p1}/sess1.jsonl', '{t1}', 'nier', 'linked', 1, 10, 100, 100), (6, 'claude-code', 'sess1', 'a1', 5, '{p1}/sess1/subagents/agent-a1.jsonl', '{t1}', 'nier', 'linked', 1, 10, 100, 100), (7, 'claude-code', 'sess9', '', NULL, '{p2}/sess9.jsonl', '{t2}', 'nier', 'linked', 2, 20, 100, 100), (8, 'claude-code', 'gone', '', NULL, '{p1}/gone.jsonl', '{t1}', 'terminal', 'linked', 1, 10, 100, 100)", p1 = proj1.display(), p2 = proj2.display(), t1 = t1.display(), t2 = t2.display()),
        r#"INSERT INTO events (id, thread_id, seq, ts, kind, role, body_json, internal, source_uuid, transcript_id) VALUES
            (100, 10, 1, 1000, 'user_text', 'user', '{"text":"hello zebra crossing"}', 0, NULL, NULL),
            (101, 10, 2, 1001, 'assistant_text', 'assistant', '{"text":"hi there"}', 0, NULL, NULL),
            (102, 10, 3, 1002, 'harness', 'system', '{"text":"internal bootstrap quokka"}', 1, NULL, NULL),
            (103, 10, 4, 1003, 'user_text', 'user', '{"text":"imported from terminal"}', 0, 'uuid-1', 5),
            (104, 11, 1, 1004, 'user_text', 'user', '{"text":"child thread talk"}', 0, NULL, NULL),
            (200, 20, 1, 1000, 'user_text', 'user', '{"text":"other topic secret walrus"}', 0, 'uuid-other', 7),
            (300, 30, 1, 1000, 'user_text', 'user', '{"text":"gacha pulls"}', 0, NULL, NULL)"#.to_string(),
        "INSERT INTO events_fts (rowid, text, thread_id, topic_id) VALUES (100, 'hello zebra crossing', 10, 1), (101, 'hi there', 10, 1), (103, 'imported from terminal', 10, 1), (104, 'child thread talk', 11, 1), (200, 'other topic secret walrus', 20, 2), (300, 'gacha pulls', 30, 3)".to_string(),
        "INSERT INTO workers (id, thread_id, engine, session_id, tmux_name, token_hash, state, started, last_activity) VALUES (1, 10, 'claude-code', 'sess1', 'nier-1', 'hash1', 'dead', 100, 100)".to_string(),
        "INSERT INTO pending (id, thread_id, worker_id, kind, payload_json, created, answered, answer_json) VALUES (3, 10, 1, 'permission', '{}', 100, 110, '{\"allow\":true}'), (4, 10, 1, 'permission', '{}', 120, NULL, NULL)".to_string(),
        "INSERT INTO items (id, kind, text, short, topic_id, thread_id, state, pending_id, event_id, laposte_mid, created, updated) VALUES (1, 'permission', 'allow ls', 'ls', 1, 10, 'closed', 3, 100, NULL, 100, 110), (2, 'later', 'water plants', 'water', 1, NULL, 'open', NULL, NULL, 'mid-1', 100, 100), (3, 'permission', 'allow rm', 'rm', 1, 10, 'open', 4, NULL, NULL, 120, 120), (4, 'later', 'other item', 'other', 2, 20, 'open', NULL, NULL, NULL, 100, 100), (5, 'check', 'gacha check', 'gc', 3, 30, 'closed', NULL, 300, NULL, 100, 100)".to_string(),
        format!("UPDATE items SET log_path = '{}/out/run.log', source_file = '{}/docs/todo.md', source_text = 'water', source_line = 3 WHERE id = 2", t1.display(), cfg.topics_dir.parent().unwrap().display()),
        format!("INSERT INTO topic_folders (id, topic_id, path, kind) VALUES (1, 1, '{}', 'current'), (2, 2, '{}', 'current'), (3, 1, '{}/Projects/alpha', 'legacy')", t1.display(), t2.display(), dir.path().display()),
        "INSERT INTO perm_rules (id, topic_id, rule_json, created) VALUES (1, 1, '{\"tool\":\"Bash\"}', 100), (2, 2, '{\"tool\":\"Read\"}', 100)".to_string(),
        "INSERT INTO sort_runs (id, topic_id, state, created) VALUES (1, NULL, 'done', 100), (2, NULL, 'done', 100)".to_string(),
        "INSERT INTO sort_proposals (id, run_id, topic_id, subject, action, target, reason, state, created) VALUES (1, 1, 1, 'topic', 'rename', 'x', 'because', 'accepted', 100), (2, 1, 2, 'topic', 'rename', 'y', 'because', 'accepted', 100), (3, 2, 1, 'topic', 'archive', NULL, 'pending one', 'pending', 100)".to_string(),
        "INSERT INTO sort_proposals (id, run_id, topic_id, subject, group_key, transcript_ids, action, reason, state, created) VALUES (4, 1, NULL, 'session_group', 'g', '[5,6]', 'attach_session', 'r', 'accepted', 100), (5, 1, NULL, 'session_group', 'g2', '[5,7]', 'attach_session', 'r', 'accepted', 100)".to_string(),
    ] {
        exec(&pool, &sql).await;
    }
    write(&t1.join("in/a.txt"), "input file");
    write(&t1.join("handoffs/10/handoff-1.md"), "handoff text");
    write(&t1.join("out/result.txt"), "result");
    write(&t2.join("in/secret.txt"), "other topic file");
    write(&cfg.scratch_dir.join("1/work/data.bin"), "scratch data");
    let line = |cwd: &Path| format!("{{\"type\":\"user\",\"cwd\":{},\"message\":\"hi\"}}\n", json_text(cwd));
    write(&proj1.join("sess1.jsonl"), &format!("{}{}", line(&t1), line(&t1.join("work"))));
    write(&proj1.join("sess1/subagents/agent-a1.jsonl"), &line(&t1));
    write(&proj2.join("sess9.jsonl"), &line(&t2));
    Source { dir, cfg, pool }
}

async fn target() -> (tempfile::TempDir, Config, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path());
    let pool = db::connect(&cfg.db_path).await.unwrap();
    for sql in [
        "INSERT INTO topics (id, name, kind, state, folder, created, updated) VALUES (1, 'existing', 'task', 'active', '/e/1', 1, 1), (2, 'alpha', 'task', 'active', '/e/2', 2, 2), (3, 'third', 'task', 'active', '/e/3', 3, 3)",
        "INSERT INTO threads (id, topic_id, title, created) VALUES (10, 1, 'e1', 1), (11, 2, 'e2', 1), (12, 3, 'e3', 1)",
        "INSERT INTO events (id, thread_id, seq, ts, kind, role, body_json) VALUES (100, 10, 1, 1, 'user_text', 'user', '{\"text\":\"keep me\"}'), (101, 11, 1, 1, 'user_text', 'user', '{\"text\":\"keep me too\"}')",
        "INSERT INTO events_fts (rowid, text, thread_id, topic_id) VALUES (100, 'keep me', 10, 1), (101, 'keep me too', 11, 2)",
        "INSERT INTO items (id, kind, text, short, topic_id, created, updated) VALUES (1, 'later', 'mine', 'mine', 1, 1, 1)",
        "INSERT INTO topic_folders (id, topic_id, path, kind) VALUES (1, 1, '/e/1', 'current')",
    ] {
        exec(&pool, sql).await;
    }
    (dir, cfg, pool)
}

fn export_opts(src: &Source, topics: &[i64], out: &Path) -> ExportOpts {
    ExportOpts { topics: topics.to_vec(), out: out.to_path_buf(), force: false, with_scratch: false, home: src.dir.path().to_path_buf() }
}

fn import_opts(dir: &Path, bundle: &Path, dry_run: bool) -> ImportOpts {
    ImportOpts { bundle: bundle.to_path_buf(), dry_run, home: dir.to_path_buf() }
}

async fn exported(src: &Source, topics: &[i64], with_scratch: bool) -> (tempfile::TempDir, PathBuf, topic_export::ExportReport) {
    let out_dir = tempfile::tempdir().unwrap();
    let out = out_dir.path().join("bundle.tar");
    let mut opts = export_opts(src, topics, &out);
    opts.with_scratch = with_scratch;
    let report = topic_export::run(&src.cfg, &opts).await.unwrap();
    (out_dir, out, report)
}

#[tokio::test]
async fn export_then_import_remaps_ids_paths_and_files() {
    let src = source().await;
    let (_keep, bundle, export) = exported(&src, &[1, 3], true).await;
    let (tdir, tcfg, tpool) = target().await;

    let report = topic_import::run(&tcfg, &import_opts(tdir.path(), &bundle, false)).await.unwrap();

    for (table, n) in &export.counts {
        let imported = report.counts.get(table).copied().unwrap_or(0);
        assert_eq!(imported, *n, "table {table}");
    }
    assert_eq!(export.counts["topics"], 2);
    assert_eq!(export.counts["threads"], 3);
    assert_eq!(export.counts["events"], 6);
    assert_eq!(export.counts["events_fts"], 5);
    assert_eq!(export.counts["items"], 4);
    assert_eq!(export.counts["transcripts"], 3);
    assert_eq!(export.counts["pending"], 1);
    assert_eq!(export.counts["workers"], 1);
    assert_eq!(export.counts["sort_proposals"], 2);
    assert_eq!(export.counts["perm_rules"], 1);
    assert_eq!(export.counts["topic_folders"], 2);

    let topics: Vec<(i64, i64, String)> = report.topics.clone();
    assert_eq!(topics.len(), 2);
    let new_alpha = topics.iter().find(|t| t.0 == 1).unwrap();
    let new_gacha = topics.iter().find(|t| t.0 == 3).unwrap();
    assert!(new_alpha.1 > 3 && new_gacha.1 > 3, "new ids do not reuse the target's: {topics:?}");
    assert_eq!(new_alpha.2, "alpha-imported", "the clashing name is suffixed");
    assert_eq!(new_gacha.2, "beta-skins");
    assert_eq!(count(&tpool, "SELECT count(*) FROM topics").await, 5);
    assert_eq!(count(&tpool, "SELECT count(*) FROM topics WHERE name = 'other'").await, 0);
    assert_eq!(count(&tpool, "SELECT count(*) FROM events WHERE body_json LIKE '%walrus%'").await, 0);
    assert_eq!(count(&tpool, "SELECT count(*) FROM transcripts WHERE session_id = 'sess9'").await, 0);

    let violations = sqlx::query("PRAGMA foreign_key_check").fetch_all(&tpool).await.unwrap();
    assert!(violations.is_empty(), "foreign keys broken: {}", violations.len());

    let new_main: i64 = count(&tpool, &format!("SELECT id FROM threads WHERE topic_id = {} AND title = 'Main'", new_alpha.1)).await;
    let new_child: i64 = count(&tpool, &format!("SELECT id FROM threads WHERE topic_id = {} AND title = 'Child'", new_alpha.1)).await;
    assert_eq!(count(&tpool, &format!("SELECT parent_thread_id FROM threads WHERE id = {new_child}")).await, new_main);
    assert_eq!(count(&tpool, &format!("SELECT moved_to_thread FROM topics WHERE id = {}", new_gacha.1)).await, new_main);
    assert_eq!(report.threads.iter().find(|t| t.0 == 10).unwrap().1, new_main);

    let seqs: Vec<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT seq FROM events WHERE thread_id = {new_main} ORDER BY seq"))).fetch_all(&tpool).await.unwrap();
    assert_eq!(seqs, vec![1, 2, 3, 4]);
    assert_eq!(count(&tpool, &format!("SELECT count(*) FROM events WHERE thread_id = {new_main} AND internal = 1")).await, 1);
    let ts: i64 = count(&tpool, &format!("SELECT ts FROM events WHERE thread_id = {new_main} AND seq = 1")).await;
    assert_eq!(ts, 1000);

    let hits: Vec<(i64, i64, i64)> = sqlx::query_as("SELECT rowid, thread_id, topic_id FROM events_fts WHERE events_fts MATCH 'zebra'").fetch_all(&tpool).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].1, hits[0].2), (new_main, new_alpha.1));
    let body: String = sqlx::query_scalar("SELECT body_json FROM events WHERE id = ?").bind(hits[0].0).fetch_one(&tpool).await.unwrap();
    assert!(body.contains("zebra"));
    assert_eq!(count(&tpool, "SELECT count(*) FROM events_fts WHERE events_fts MATCH 'keep'").await, 2);

    let imported_event_tr: i64 = count(&tpool, &format!("SELECT transcript_id FROM events WHERE thread_id = {new_main} AND seq = 4")).await;
    let (tr_path, tr_thread, tr_topic): (String, i64, i64) = sqlx::query_as("SELECT path, thread_id, topic_id FROM transcripts WHERE id = ?").bind(imported_event_tr).fetch_one(&tpool).await.unwrap();
    assert_eq!((tr_thread, tr_topic), (new_main, new_alpha.1));
    let new_topic_dir = tcfg.topics_dir.join(new_alpha.1.to_string());
    let new_proj = tcfg.claude_projects_dir.join(project_dir_name(&new_topic_dir));
    assert_eq!(std::path::Path::new(&tr_path), new_proj.join("sess1.jsonl"));
    let sub_parent: i64 = count(&tpool, "SELECT parent_id FROM transcripts WHERE agent_id = 'a1'").await;
    assert_eq!(sub_parent, imported_event_tr);

    let folder: String = sqlx::query_scalar("SELECT folder FROM topics WHERE id = ?").bind(new_alpha.1).fetch_one(&tpool).await.unwrap();
    assert_eq!(folder, new_topic_dir.to_string_lossy());
    let paths: Vec<String> = sqlx::query_scalar("SELECT path FROM topic_folders WHERE topic_id = ? ORDER BY id").bind(new_alpha.1).fetch_all(&tpool).await.unwrap();
    assert_eq!(paths, vec![new_topic_dir.to_string_lossy().into_owned(), format!("{}/Projects/alpha", tdir.path().display())]);
    let src_root = src.dir.path().to_string_lossy().into_owned();
    for sql in ["SELECT count(*) FROM topics WHERE folder LIKE ?1 || '%'", "SELECT count(*) FROM topic_folders WHERE path LIKE ?1 || '%'", "SELECT count(*) FROM transcripts WHERE path LIKE ?1 || '%' OR start_cwd LIKE ?1 || '%'", "SELECT count(*) FROM items WHERE log_path LIKE ?1 || '%' OR source_file LIKE ?1 || '%'"] {
        let n: i64 = sqlx::query_scalar(sql).bind(&src_root).fetch_one(&tpool).await.unwrap();
        assert_eq!(n, 0, "{sql}");
    }
    let log: String = sqlx::query_scalar("SELECT log_path FROM items WHERE short = 'water'").fetch_one(&tpool).await.unwrap();
    assert_eq!(Path::new(&log), new_topic_dir.join("out/run.log"));
    assert_eq!(count(&tpool, "SELECT count(*) FROM items WHERE short = 'water' AND laposte_mid IS NULL").await, 1);

    let (state, line): (String, Option<String>) = sqlx::query_as("SELECT state, closed_line FROM items WHERE short = 'rm'").fetch_one(&tpool).await.unwrap();
    assert_eq!(state, "dismissed");
    assert!(line.unwrap().contains("not carried over"));
    let pending_thread: i64 = count(&tpool, "SELECT p.thread_id FROM items i JOIN pending p ON p.id = i.pending_id WHERE i.short = 'ls'").await;
    assert_eq!(pending_thread, new_main);

    let ev_item: (i64, i64) = sqlx::query_as("SELECT i.event_id, e.thread_id FROM items i JOIN events e ON e.id = i.event_id WHERE i.short = 'ls'").fetch_one(&tpool).await.unwrap();
    assert_eq!(ev_item.1, new_main);

    let (worker_state, tmux, session): (String, String, String) = sqlx::query_as("SELECT state, tmux_name, session_id FROM workers WHERE thread_id = ?").bind(new_main).fetch_one(&tpool).await.unwrap();
    assert_eq!((worker_state.as_str(), session.as_str()), ("dead", "sess1"));
    assert!(tmux.starts_with("nier-"));
    assert_eq!(count(&tpool, "SELECT count(*) FROM slots WHERE topic_id IS NOT NULL").await, 0);

    let groups: Vec<String> = sqlx::query_scalar("SELECT transcript_ids FROM sort_proposals WHERE subject = 'session_group'").fetch_all(&tpool).await.unwrap();
    assert_eq!(groups.len(), 1);
    let ids: Vec<i64> = serde_json::from_str(&groups[0]).unwrap();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&imported_event_tr));

    assert_eq!(std::fs::read_to_string(new_topic_dir.join("in/a.txt")).unwrap(), "input file");
    assert_eq!(std::fs::read_to_string(new_topic_dir.join("handoffs/10/handoff-1.md")).unwrap(), "handoff text");
    assert_eq!(std::fs::read_to_string(new_topic_dir.join("out/result.txt")).unwrap(), "result");
    assert!(!new_topic_dir.join("in/secret.txt").exists());
    assert_eq!(std::fs::read_to_string(tcfg.scratch_dir.join(new_alpha.1.to_string()).join("work/data.bin")).unwrap(), "scratch data");
    assert!(new_topic_dir.join("pending").is_dir());
    assert!(tcfg.topics_dir.join(new_gacha.1.to_string()).join("in").is_dir());

    let main = std::fs::read_to_string(new_proj.join("sess1.jsonl")).unwrap();
    let lines: Vec<&str> = main.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains(&format!("\"cwd\":{}", json_text(&new_topic_dir))), "{}", lines[0]);
    assert!(lines[1].contains(&format!("\"cwd\":{}", json_text(&new_topic_dir.join("work")))), "{}", lines[1]);
    assert!(!main.contains(&src_root));
    let sub = std::fs::read_to_string(new_proj.join("sess1/subagents/agent-a1.jsonl")).unwrap();
    assert!(sub.contains(json_text(&new_topic_dir).trim_matches('"')));
    assert!(!tcfg.claude_projects_dir.join(project_dir_name(&tcfg.topics_dir.join("2"))).exists());
    assert!(export.lines.iter().any(|l| l.contains("gone.jsonl") && l.starts_with("WARN")), "{:?}", export.lines);

    assert_eq!(count(&src.pool, "SELECT count(*) FROM topics").await, 3, "the source is untouched");
    assert!(src.cfg.topics_dir.join("1/in/a.txt").exists());
}

#[tokio::test]
async fn a_second_import_of_the_same_bundle_is_refused_and_changes_nothing() {
    let src = source().await;
    let (_keep, bundle, _) = exported(&src, &[1], false).await;
    let (tdir, tcfg, tpool) = target().await;
    topic_import::run(&tcfg, &import_opts(tdir.path(), &bundle, false)).await.unwrap();
    let before = (count(&tpool, "SELECT count(*) FROM topics").await, count(&tpool, "SELECT count(*) FROM events").await, count(&tpool, "SELECT count(*) FROM events_fts").await);
    let err = topic_import::run(&tcfg, &import_opts(tdir.path(), &bundle, false)).await.unwrap_err();
    assert!(matches!(err, ServiceError::Conflict(ref m) if m.contains("already")), "{err}");
    let after = (count(&tpool, "SELECT count(*) FROM topics").await, count(&tpool, "SELECT count(*) FROM events").await, count(&tpool, "SELECT count(*) FROM events_fts").await);
    assert_eq!(before, after);
}

#[tokio::test]
async fn dry_run_reports_and_writes_nothing() {
    let src = source().await;
    let (_keep, bundle, _) = exported(&src, &[1], true).await;
    let (tdir, tcfg, tpool) = target().await;
    let report = topic_import::run(&tcfg, &import_opts(tdir.path(), &bundle, true)).await.unwrap();
    assert_eq!(report.topics.len(), 1);
    assert_eq!(report.counts["events"], 5);
    assert!(report.lines.iter().any(|l| l.contains("DRY RUN")));
    assert!(report.lines.iter().any(|l| l.starts_with("WOULD COPY")));
    assert_eq!(count(&tpool, "SELECT count(*) FROM topics").await, 3);
    assert_eq!(count(&tpool, "SELECT count(*) FROM events").await, 2);
    assert_eq!(count(&tpool, "SELECT count(*) FROM events_fts").await, 2);
    assert!(!tcfg.topics_dir.exists() || std::fs::read_dir(&tcfg.topics_dir).unwrap().next().is_none());
    assert!(!tcfg.claude_projects_dir.exists());
    assert!(!tcfg.scratch_dir.exists());
    let second = topic_import::run(&tcfg, &import_opts(tdir.path(), &bundle, false)).await.unwrap();
    assert_eq!(second.topics.len(), 1, "a real run still works after a dry run");
}

#[tokio::test]
async fn a_schema_mismatch_is_refused() {
    let src = source().await;
    let (keep, bundle, _) = exported(&src, &[1], false).await;
    let unpack = keep.path().join("unpack");
    std::fs::create_dir_all(&unpack).unwrap();
    assert!(std::process::Command::new("tar").arg("-xf").arg(&bundle).arg("-C").arg(&unpack).status().unwrap().success());
    let manifest_path = unpack.join("manifest.json");
    let mut manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    let version = manifest["schema_version"].as_i64().unwrap();
    manifest["schema_version"] = serde_json::json!(version - 1);
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();
    let old = keep.path().join("old.tar");
    assert!(std::process::Command::new("tar").arg("-cf").arg(&old).arg("-C").arg(&unpack).arg(".").status().unwrap().success());
    let (tdir, tcfg, tpool) = target().await;
    let err = topic_import::run(&tcfg, &import_opts(tdir.path(), &old, false)).await.unwrap_err();
    assert!(matches!(err, ServiceError::Conflict(ref m) if m.contains("schema mismatch")), "{err}");
    assert_eq!(count(&tpool, "SELECT count(*) FROM topics").await, 3);
}

#[tokio::test]
async fn import_refuses_while_the_service_answers() {
    let src = source().await;
    let (_keep, bundle, _) = exported(&src, &[1], false).await;
    let (tdir, mut tcfg, tpool) = target().await;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    tcfg.http_addr = listener.local_addr().unwrap().to_string();
    let err = topic_import::run(&tcfg, &import_opts(tdir.path(), &bundle, false)).await.unwrap_err();
    assert!(matches!(err, ServiceError::Conflict(ref m) if m.contains("stop the service")), "{err}");
    assert_eq!(count(&tpool, "SELECT count(*) FROM topics").await, 3);
}

#[tokio::test]
async fn export_refuses_a_running_worker_unless_forced() {
    let src = source().await;
    exec(&src.pool, "INSERT INTO workers (id, thread_id, engine, session_id, tmux_name, token_hash, state, started, last_activity) VALUES (2, 11, 'claude-code', 'live-sess', 'nier-2', 'h2', 'warm', 1, 1)").await;
    let out_dir = tempfile::tempdir().unwrap();
    let out = out_dir.path().join("b.tar");
    let err = topic_export::run(&src.cfg, &export_opts(&src, &[1], &out)).await.unwrap_err();
    assert!(matches!(err, ServiceError::Conflict(ref m) if m.contains("worker is running")), "{err}");
    assert!(!out.exists());
    let mut forced = export_opts(&src, &[1], &out);
    forced.force = true;
    let report = topic_export::run(&src.cfg, &forced).await.unwrap();
    assert!(report.lines.iter().any(|l| l.starts_with("WARN worker running")));
    assert!(out.exists());
    let again = topic_export::run(&src.cfg, &forced).await.unwrap_err();
    assert!(matches!(again, ServiceError::Conflict(ref m) if m.contains("never overwrites")), "{again}");
    assert_eq!(count(&src.pool, "SELECT count(*) FROM workers WHERE state = 'warm'").await, 1, "the source worker row is untouched");
}

#[tokio::test]
async fn an_unknown_topic_is_refused_and_leaves_no_staging_folder() {
    let src = source().await;
    let out_dir = tempfile::tempdir().unwrap();
    let out = out_dir.path().join("b.tar");
    let err = topic_export::run(&src.cfg, &export_opts(&src, &[1, 99], &out)).await.unwrap_err();
    assert!(matches!(err, ServiceError::BadRequest(ref m) if m.contains("99")), "{err}");
    assert_eq!(std::fs::read_dir(out_dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn exporting_scratch_warns_about_git_worktrees() {
    let src = source().await;
    write(&src.cfg.scratch_dir.join("1/work/wt/.git"), "gitdir: /r/.git/worktrees/wt\n");
    let marker = "WARN 1 git worktree(s) in the scratch work/ of topic 1";
    let (_keep, _bundle, report) = exported(&src, &[1], true).await;
    assert!(report.lines.iter().any(|l| l.starts_with(marker) && l.contains("recreate each one with git worktree add")));
    let (_keep2, _bundle2, report) = exported(&src, &[1], false).await;
    assert!(!report.lines.iter().any(|l| l.starts_with(marker)));
}

#[tokio::test]
async fn the_bundle_names_the_source_and_leaves_scratch_out_by_default() {
    let src = source().await;
    let (keep, bundle, _) = exported(&src, &[1], false).await;
    let unpack = keep.path().join("unpack");
    std::fs::create_dir_all(&unpack).unwrap();
    assert!(std::process::Command::new("tar").arg("-xf").arg(&bundle).arg("-C").arg(&unpack).status().unwrap().success());
    let manifest: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(unpack.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["source_home"], src.dir.path().to_string_lossy().as_ref());
    assert_eq!(manifest["source_topics"], src.cfg.topics_dir.to_string_lossy().as_ref());
    assert_eq!(manifest["source_scratch"], src.cfg.scratch_dir.to_string_lossy().as_ref());
    assert_eq!(manifest["schema_version"], db::known_migration());
    assert!(manifest["build"].is_string() && manifest["source_host"].is_string());
    assert!(!unpack.join("scratch").exists());
    assert!(unpack.join("topics/1/in/a.txt").is_file());
    assert!(!unpack.join("topics/2").exists());
    assert!(unpack.join("db/events.jsonl").is_file());
}
