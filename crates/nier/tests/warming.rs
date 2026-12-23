mod common;
use nier::services::{warming, workers};
use serde_json::json;
use std::time::Duration;

const MIN: i64 = 60_000;

async fn warm_worker(env: &common::Env, ctx: i64) -> (i64, std::sync::Arc<nier::services::workers::Running>) {
    let t = env.new_thread("job").await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 2).await;
    let running = env.state.workers.get(t).unwrap();
    let mut ready = false;
    let mut seen = (0, 0);
    let mut stable = 0;
    for _ in 0..1000 {
        {
            let s = running.status_for_tests();
            let now = (s.last_activity, s.context_tokens);
            if s.session_id.is_some() && !s.working && s.context_tokens > 0 && now == seen {
                stable += 1;
            } else {
                stable = 0;
            }
            seen = now;
        }
        if stable >= 10 {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(ready, "worker never settled with a session id");
    running.status_for_tests().context_tokens = ctx;
    (t, running)
}

fn fake_mod(dir: std::path::PathBuf, reply_ok: bool) {
    tokio::spawn(async move {
        loop {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.filter_map(|e| e.ok()) {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "request") {
                        let body: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_default()).unwrap_or_default();
                        let _ = std::fs::remove_file(&p);
                        let reply = if reply_ok { json!({"id": body["id"], "ok": true, "cache_read": 120000, "input": 5, "output": 4}) } else { json!({"id": body["id"], "ok": false, "reason": "busy"}) };
                        let _ = std::fs::write(p.with_extension("answer"), reply.to_string());
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    });
}

fn fresh_limits(env: &common::Env, now: i64) {
    std::fs::write(&env.state.config.rate_limits_path, format!(r#"{{"five_hour":{{"used_percentage":20}},"seven_day":{{"used_percentage":10}},"updated_at":{}}}"#, now / 1000)).unwrap();
}

fn set_idle(running: &workers::Running, idle_ms: i64, now: i64) {
    let mut s = running.status_for_tests();
    s.last_activity = now - idle_ms;
    s.last_growth = now - idle_ms;
    s.last_warm = 0;
}

#[tokio::test]
async fn a_medium_idle_worker_is_warmed_through_a_request_file_and_recorded() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 1);
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["ok"], true);
    assert_eq!(rows[0]["cache_read"], 120000);
    assert_eq!(rows[0]["session_id"], format!("session-nier-1"));
    assert_eq!(warming::tick(&env.state, now + 10 * MIN).await, 0);
    fresh_limits(&env, now + 56 * MIN);
    assert_eq!(warming::tick(&env.state, now + 56 * MIN).await, 1);
    let events = env.events(t).await;
    assert_eq!(events.len(), 2);
}

#[tokio::test]
async fn a_worker_found_again_after_a_restart_is_warmed_by_its_own_context() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, _) = warm_worker(&env, 10_000).await;
    env.engine.set_context("nier-1", "claude-opus-5-5", 120_000);
    let fresh = nier::AppState::new(env.state.pool.clone(), env.state.config.clone(), env.engine.clone(), env.sink.clone());
    workers::rebuild(&fresh).await.unwrap();
    let running = fresh.workers.get(t).unwrap();
    assert_eq!(running.status_for_tests().context_tokens, 0);
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&fresh, now).await, 1);
}

#[tokio::test]
async fn small_busy_blocked_late_and_guarded_workers_are_not_warmed() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 10_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    running.status_for_tests().context_tokens = 120_000;
    running.status_for_tests().working = true;
    let reads = env.engine.context_reads();
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert_eq!(env.engine.context_reads(), reads + 2);
    running.status_for_tests().working = false;
    set_idle(&running, 3 * 60 * MIN, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    set_idle(&running, 56 * MIN, now);
    std::fs::write(&env.state.config.rate_limits_path, format!(r#"{{"five_hour":{{"used_percentage":95}},"seven_day":{{"used_percentage":10}},"updated_at":{}}}"#, now / 1000)).unwrap();
    assert_eq!(warming::tick(&env.state, now).await, 0);
    std::fs::write(&env.state.config.rate_limits_path, format!(r#"{{"five_hour":{{"used_percentage":20}},"seven_day":{{"used_percentage":10}},"updated_at":{}}}"#, now / 1000)).unwrap();
    sqlx::query("INSERT INTO pending (thread_id, kind, payload_json, created) VALUES (?, 'question', '{}', 1)").bind(t).execute(&env.state.pool).await.unwrap();
    assert_eq!(warming::tick(&env.state, now).await, 0);
    sqlx::query("UPDATE pending SET answered = 2").execute(&env.state.pool).await.unwrap();
    assert_eq!(warming::tick(&env.state, now).await, 1);
}

#[tokio::test]
async fn failed_or_unanswered_warmups_are_recorded_as_failures() {
    let env = common::env_with(|c| c.warm_wait_secs = 3).await;
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert!(!env.state.config.warm_dir.join("session-nier-1.request").exists());
    fake_mod(env.state.config.warm_dir.clone(), false);
    set_idle(&running, 57 * MIN, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    let reasons: Vec<_> = rows.as_array().unwrap().iter().map(|r| r["reason"].as_str().unwrap().to_string()).collect();
    assert_eq!(reasons, vec!["busy", "no answer from the session"]);
}

#[tokio::test]
async fn idle_swap_waits_for_the_warm_window_of_big_contexts() {
    let env = common::env().await;
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 90 * MIN, now);
    assert_eq!(workers::sweep_once(&env.state, now).await.swapped, 0);
    set_idle(&running, 125 * MIN, now);
    assert_eq!(workers::sweep_once(&env.state, now).await.swapped, 1);
    let _ = t;
}

fn set_link(env: &common::Env, state: &str) {
    let wifi = env.state.config.net_dir.join("wlan0");
    std::fs::create_dir_all(wifi.join("device")).unwrap();
    std::fs::write(wifi.join("operstate"), state).unwrap();
}

struct FullAether(std::sync::atomic::AtomicI64);

#[async_trait::async_trait]
impl nier::services::usage::JsonApi for FullAether {
    async fn get(&self, _: &str) -> Result<serde_json::Value, String> {
        Ok(json!({"pool": {"live": self.0.load(std::sync::atomic::Ordering::Relaxed), "total": 2, "fiveHour": {"usedPct": 100}, "sevenDay": {"usedPct": 40}}}))
    }
}

#[tokio::test]
async fn while_every_account_is_full_no_worker_is_swapped_or_called_stuck() {
    let mut env = common::env_with(|c| c.stuck_secs = 0).await;
    let api = std::sync::Arc::new(FullAether(0.into()));
    env.state.usage = std::sync::Arc::new(nier::services::stats::Aether::new(api.clone()));
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    warming::refresh_limits(&env.state, now).await;
    set_idle(&running, 125 * MIN, now);
    assert_eq!(workers::sweep_once(&env.state, now).await.swapped, 0);
    env.engine.set_silent(true);
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "waits for the reset"}))).await;
    env.settle(t).await;
    assert_eq!(workers::sweep_once(&env.state, now + MIN).await.stuck, 0);
    api.0.store(1, std::sync::atomic::Ordering::Relaxed);
    warming::refresh_limits(&env.state, now + 3 * MIN).await;
    assert_eq!(workers::sweep_once(&env.state, now + 4 * MIN).await.stuck, 1, "a real hang is still reported");
}

#[tokio::test]
async fn an_idle_worker_keeps_its_session_while_the_machine_is_offline() {
    let env = common::env().await;
    let (_, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 125 * MIN, now);
    set_link(&env, "down");
    assert_eq!(workers::sweep_once(&env.state, now).await.swapped, 0);
    set_link(&env, "up");
    assert_eq!(workers::sweep_once(&env.state, now).await.swapped, 1);
}

#[tokio::test]
async fn limits_missing_while_offline_are_reported_only_when_they_stay_away_afterwards() {
    let env = common::env().await;
    let now = nier::db::now_ms();
    let count = || env.sink.count_of(nier::services::bugs::BugKind::LimitsUnavailable);
    set_link(&env, "down");
    warming::refresh_limits(&env.state, now).await;
    set_link(&env, "up");
    warming::refresh_limits(&env.state, now + MIN).await;
    assert_eq!(count(), 0);
    warming::refresh_limits(&env.state, now + 17 * MIN).await;
    assert_eq!(count(), 1);
}

struct PoolAether(std::sync::Mutex<f64>);

#[async_trait::async_trait]
impl nier::services::usage::JsonApi for PoolAether {
    async fn get(&self, path: &str) -> Result<serde_json::Value, String> {
        if path == "/api/statusline" {
            return Ok(json!({"pool": {"fiveHour": {"usedPct": 10}, "sevenDay": {"usedPct": *self.0.lock().unwrap()}}}));
        }
        Err("not served".into())
    }
}

#[tokio::test]
async fn aether_limits_guard_warming_when_no_terminal_session_writes_the_file() {
    let mut env = common::env().await;
    let pool = std::sync::Arc::new(PoolAether(std::sync::Mutex::new(95.5)));
    env.state.usage = std::sync::Arc::new(nier::services::stats::Aether::new(pool.clone()));
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (_, running) = warm_worker(&env, 120_000).await;
    let _ = std::fs::remove_file(&env.state.config.rate_limits_path);
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert!(!warming::guards_ok(&env.state, now));
    *pool.0.lock().unwrap() = 40.0;
    let later = now + 3 * MIN;
    set_idle(&running, 56 * MIN, later);
    assert_eq!(warming::tick(&env.state, later).await, 1);
}

#[tokio::test]
async fn missing_aether_limits_are_reported_once_the_cached_ones_are_too_old() {
    let env = common::env().await;
    let now = nier::db::now_ms();
    warming::refresh_limits(&env.state, now).await;
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::LimitsUnavailable), 1);
}

#[tokio::test]
async fn the_guard_refuses_to_warm_without_fresh_limits() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    let _ = std::fs::remove_file(&env.state.config.rate_limits_path);
    assert!(!warming::guards_ok(&env.state, now), "no limits file");
    assert_eq!(warming::tick(&env.state, now).await, 0);
    std::fs::write(&env.state.config.rate_limits_path, "{not json").unwrap();
    assert_eq!(warming::tick(&env.state, now).await, 0);
    fresh_limits(&env, now - 16 * MIN);
    assert_eq!(warming::tick(&env.state, now).await, 0, "limits older than 15 minutes");
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    assert!(rows.as_array().unwrap().is_empty());
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 1);
}

#[tokio::test]
async fn an_engine_without_warming_is_never_warmed() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (_, tp) = env.call("POST", "/api/topics", Some(json!({"name": "pied", "kind": "task"}))).await;
    let t = tp["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{t}/engine"), Some(json!({"engine": "pi"}))).await;
    env.call("POST", &format!("/api/threads/{t}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(t, 3).await;
    let running = env.state.workers.get(t).unwrap();
    for _ in 0..200 {
        let ready = {
            let s = running.status_for_tests();
            s.session_id.is_some() && !s.working
        };
        if ready {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    running.status_for_tests().context_tokens = 120_000;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
}

#[tokio::test]
async fn without_a_usage_source_the_guard_refuses_even_with_a_fresh_limits_file() {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (_, running) = warm_worker(&env, 120_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    fresh_limits(&env, now);
    assert!(!warming::guards_ok(&env.state, now));
    assert_eq!(warming::tick(&env.state, now).await, 0);
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::LimitsUnavailable), 0, "usage off on purpose is not a bug");
}
