mod common;
use nier::db::transcripts::{self as tq, NewTranscript};
use serde_json::json;
use std::path::{Path, PathBuf};

const DAY: i64 = 86_400_000;

fn new(engine: &str, session: &str, agent: &str, path: &Path, state: &str) -> NewTranscript {
    NewTranscript { engine: engine.into(), session_id: session.into(), agent_id: agent.into(), parent_id: None, path: path.to_string_lossy().into_owned(), start_cwd: Some("/w".into()), origin: "terminal".into(), state: state.into(), cull_reason: (state == "culled").then(|| "empty".to_string()), topic_id: None, thread_id: None, started: 10, ended: Some(20), title: None, user_msgs: 1, bytes: 10, first_user: None, scanned: nier::db::now_ms() }
}

fn file(path: &Path, text: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    path.to_path_buf()
}

async fn set_culled_at(env: &common::Env, id: i64, at: i64) {
    sqlx::query("UPDATE transcripts SET culled_at = ? WHERE id = ?").bind(at).bind(id).execute(&env.state.pool).await.unwrap();
}

async fn by_person(env: &common::Env, id: i64) {
    tq::set_culled_by(&env.state.pool, id, "person").await.unwrap();
}

async fn raw_deleted(env: &common::Env, id: i64) -> Option<i64> {
    sqlx::query_scalar("SELECT raw_deleted FROM transcripts WHERE id = ?").bind(id).fetch_one(&env.state.pool).await.unwrap()
}

struct Fx {
    env: common::Env,
    claude_main: PathBuf,
    claude_dir: PathBuf,
    pi: PathBuf,
    codex: PathBuf,
    ids: [i64; 3],
}

async fn fixture() -> Fx {
    let env = common::env().await;
    let c = env.state.config.clone();
    let claude_main = file(&c.claude_projects_dir.join("p/s1.jsonl"), "main");
    let claude_dir = c.claude_projects_dir.join("p/s1");
    file(&claude_dir.join("subagents/agent-a.jsonl"), "sub");
    file(&claude_dir.join("tool-results/r.txt"), "result");
    let pi = file(&c.pi_sessions_dir.join("d/2026_pi1.jsonl"), "pi");
    let codex = file(&c.codex_sessions_dirs[1].join("2026/x.jsonl"), "codex");
    let a = tq::upsert(&env.state.pool, &new("claude-code", "s1", "", &claude_main, "culled")).await.unwrap();
    let sub = new("claude-code", "s1", "a", &claude_dir.join("subagents/agent-a.jsonl"), "culled");
    let mut sub = sub;
    sub.parent_id = Some(a.id);
    tq::upsert(&env.state.pool, &sub).await.unwrap();
    let b = tq::upsert(&env.state.pool, &new("pi", "pi1", "", &pi, "culled")).await.unwrap();
    let d = tq::upsert(&env.state.pool, &new("codex", "cx1", "", &codex, "culled")).await.unwrap();
    for id in [a.id, b.id, d.id] {
        by_person(&env, id).await;
    }
    Fx { env, claude_main, claude_dir, pi, codex, ids: [a.id, b.id, d.id] }
}

#[tokio::test]
async fn uc_history_11_raw_files_of_sessions_culled_30_days_ago_are_deleted_dry_run_first() {
    let fx = fixture().await;
    let now = nier::db::now_ms();
    set_culled_at(&fx.env, fx.ids[0], now - 31 * DAY).await;
    set_culled_at(&fx.env, fx.ids[1], now - 29 * DAY).await;
    set_culled_at(&fx.env, fx.ids[2], now - 40 * DAY).await;
    let (s, v) = fx.env.call("POST", "/api/upkeep/culled", None).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["dry_run"].as_bool(), v["sessions"].as_i64(), v["files"].as_i64(), v["bytes"].as_i64()), (Some(true), Some(2), Some(4), Some(4 + 3 + 6 + 5)));
    assert!(!v.to_string().contains(".jsonl") && !v.to_string().contains("s1"));
    assert!(fx.claude_main.exists() && fx.codex.exists());

    let (_, v) = fx.env.call("POST", "/api/upkeep/culled", Some(json!({"dry_run": false}))).await;
    assert_eq!(v["sessions"], 2);
    assert!(!fx.claude_main.exists() && !fx.claude_dir.exists() && !fx.codex.exists());
    assert!(fx.pi.exists());
    assert!(raw_deleted(&fx.env, fx.ids[0]).await.is_some() && raw_deleted(&fx.env, fx.ids[2]).await.is_some());
    assert!(raw_deleted(&fx.env, fx.ids[1]).await.is_none());
    let sub = tq::find(&fx.env.state.pool, "claude-code", "s1", "a").await.unwrap().unwrap();
    assert!(raw_deleted(&fx.env, sub.id).await.is_some());
    let (_, again) = fx.env.call("POST", "/api/upkeep/culled", Some(json!({"dry_run": false}))).await;
    assert_eq!(again["sessions"], 0);
}

#[cfg(unix)]
#[tokio::test]
async fn only_culled_rows_and_only_paths_under_the_roots_are_touched() {
    let fx = fixture().await;
    let now = nier::db::now_ms();
    let outside = file(&fx.env.dir.path().join("elsewhere/o.jsonl"), "precious");
    let row = tq::upsert(&fx.env.state.pool, &new("claude-code", "o1", "", &outside, "culled")).await.unwrap();
    let linked = file(&fx.env.state.config.claude_projects_dir.join("p/linked.jsonl"), "keep");
    let lrow = tq::upsert(&fx.env.state.pool, &new("claude-code", "l1", "", &linked, "linked")).await.unwrap();
    let target = file(&fx.env.dir.path().join("elsewhere/real.jsonl"), "precious2");
    let link = fx.env.state.config.claude_projects_dir.join("p/sym.jsonl");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let srow = tq::upsert(&fx.env.state.pool, &new("claude-code", "sy", "", &link, "culled")).await.unwrap();
    for id in [row.id, lrow.id, srow.id] {
        set_culled_at(&fx.env, id, now - 90 * DAY).await;
        by_person(&fx.env, id).await;
    }
    let (_, v) = fx.env.call("POST", "/api/upkeep/culled", Some(json!({"dry_run": false}))).await;
    assert_eq!(v["sessions"], 2, "{v}");
    assert!(outside.exists() && target.exists() && linked.exists());
    assert!(link.symlink_metadata().is_ok());
}

#[tokio::test]
async fn automatic_and_agent_culls_keep_their_raw_files_and_a_person_cull_loses_them() {
    let env = common::env().await;
    let c = env.state.config.clone();
    let auto = file(&c.pi_sessions_dir.join("d/2026_auto.jsonl"), "auto");
    let by_agent = file(&c.pi_sessions_dir.join("d/2026_agent.jsonl"), "agent");
    let by_rom = file(&c.pi_sessions_dir.join("d/2026_rom.jsonl"), "rom");
    let a = tq::upsert(&env.state.pool, &new("pi", "auto", "", &auto, "culled")).await.unwrap();
    let g = tq::upsert(&env.state.pool, &new("pi", "agent", "", &by_agent, "unsorted")).await.unwrap();
    let r = tq::upsert(&env.state.pool, &new("pi", "rom", "", &by_rom, "unsorted")).await.unwrap();
    nier::services::transcript_change::cull(&env.state, g.id, "throwaway", "agent:sorter", false).await.unwrap();
    nier::services::transcript_change::cull(&env.state, r.id, "throwaway", "rom", false).await.unwrap();
    let by = |id: i64| {
        let pool = env.state.pool.clone();
        async move { sqlx::query_scalar::<_, Option<String>>("SELECT culled_by FROM transcripts WHERE id = ?").bind(id).fetch_one(&pool).await.unwrap() }
    };
    assert_eq!((by(a.id).await, by(g.id).await, by(r.id).await), (None, Some("agent".to_string()), Some("person".to_string())));
    for id in [a.id, g.id, r.id] {
        set_culled_at(&env, id, nier::db::now_ms() - 90 * DAY).await;
    }
    let (_, v) = env.call("POST", "/api/upkeep/culled", Some(json!({"dry_run": false}))).await;
    assert_eq!(v["sessions"], 1, "{v}");
    assert!(auto.exists() && by_agent.exists());
    assert!(!by_rom.exists());
    assert!(raw_deleted(&env, a.id).await.is_none() && raw_deleted(&env, g.id).await.is_none());
    assert_eq!(tq::get(&env.state.pool, a.id).await.unwrap().unwrap().state, "culled", "an automatic cull stays hidden");
    tq::set_state(&env.state.pool, g.id, "unsorted", None, None, None).await.unwrap();
    assert_eq!(by(g.id).await, None, "leaving the culled state forgets who culled");
}

#[tokio::test]
async fn culling_sets_culled_at_and_a_new_state_clears_it() {
    let env = common::env().await;
    let p = file(&env.state.config.pi_sessions_dir.join("d/2026_a.jsonl"), "x");
    let row = tq::upsert(&env.state.pool, &new("pi", "a", "", &p, "unsorted")).await.unwrap();
    assert!(tq::culled_at(&env.state.pool, row.id).await.unwrap().is_none());
    tq::set_state(&env.state.pool, row.id, "culled", Some("empty"), None, None).await.unwrap();
    let at = tq::culled_at(&env.state.pool, row.id).await.unwrap().unwrap();
    assert!(nier::db::now_ms() - at < 5000);
    set_culled_at(&env, row.id, at - 1000).await;
    tq::set_state(&env.state.pool, row.id, "culled", Some("empty"), None, None).await.unwrap();
    assert_eq!(tq::culled_at(&env.state.pool, row.id).await.unwrap(), Some(at - 1000));
    tq::set_state(&env.state.pool, row.id, "unsorted", None, None, None).await.unwrap();
    assert!(tq::culled_at(&env.state.pool, row.id).await.unwrap().is_none());
    let fresh = tq::upsert(&env.state.pool, &new("pi", "b", "", &p, "culled")).await.unwrap();
    assert!(tq::culled_at(&env.state.pool, fresh.id).await.unwrap().is_some());
}

#[tokio::test]
async fn undo_of_a_cull_whose_raw_files_are_gone_is_409_with_a_hint() {
    let env = common::env().await;
    let p = file(&env.state.config.pi_sessions_dir.join("d/2026_u.jsonl"), "x");
    let row = tq::upsert(&env.state.pool, &new("pi", "u", "", &p, "unsorted")).await.unwrap();
    let out = nier::services::transcript_change::cull(&env.state, row.id, "throwaway", "test", false).await.unwrap();
    let applied = out.id.unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/applied/{applied}/undo"), Some(json!({"dry_run": true}))).await;
    assert_eq!(s, 200, "{v}");
    set_culled_at(&env, row.id, nier::db::now_ms() - 31 * DAY).await;
    let (_, rep) = env.call("POST", "/api/upkeep/culled", Some(json!({"dry_run": false}))).await;
    assert_eq!(rep["sessions"], 1);
    assert!(!p.exists());
    let (s, v) = env.call("POST", &format!("/api/sort/applied/{applied}/undo"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("raw files"), "{v}");
    assert_eq!(tq::get(&env.state.pool, row.id).await.unwrap().unwrap().state, "culled");
}

#[tokio::test]
async fn migration_0012_backfills_culled_at_for_rows_already_culled() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let (before, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| p.file_name().unwrap().to_string_lossy().as_ref() < "0012");
    for f in &before {
        sqlx::raw_sql(sqlx::AssertSqlSafe(std::fs::read_to_string(f).unwrap())).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO transcripts (engine, session_id, path, origin, state, started, scanned) VALUES ('pi', 'a', '/x', 'terminal', 'culled', 1, 1), ('pi', 'b', '/y', 'terminal', 'unsorted', 1, 1)").execute(&pool).await.unwrap();
    for f in &rest {
        sqlx::raw_sql(sqlx::AssertSqlSafe(std::fs::read_to_string(f).unwrap())).execute(&pool).await.unwrap();
    }
    let rows: Vec<(String, Option<i64>, Option<i64>)> = sqlx::query_as("SELECT session_id, culled_at, raw_deleted FROM transcripts ORDER BY session_id").fetch_all(&pool).await.unwrap();
    assert!(rows[0].1.is_some_and(|t| t > 1_700_000_000_000) && rows[0].2.is_none());
    assert_eq!((rows[1].1, rows[1].2), (None, None));
}
