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
            let s = running.status.lock().unwrap();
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
    running.status.lock().unwrap().context_tokens = ctx;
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

fn set_idle(running: &workers::Running, idle_ms: i64, now: i64) {
    let mut s = running.status.lock().unwrap();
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
    assert_eq!(warming::tick(&env.state, now).await, 1);
    let (_, rows) = env.call("GET", &format!("/api/threads/{t}/warmups"), None).await;
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["ok"], true);
    assert_eq!(rows[0]["cache_read"], 120000);
    assert_eq!(rows[0]["session_id"], format!("session-nier-1"));
    assert_eq!(warming::tick(&env.state, now + 10 * MIN).await, 0);
    assert_eq!(warming::tick(&env.state, now + 56 * MIN).await, 1);
    let events = env.events(t).await;
    assert_eq!(events.len(), 2);
}

#[tokio::test]
async fn small_busy_blocked_late_and_guarded_workers_are_not_warmed() {
    let env = common::env().await;
    fake_mod(env.state.config.warm_dir.clone(), true);
    let (t, running) = warm_worker(&env, 10_000).await;
    let now = nier::db::now_ms();
    set_idle(&running, 56 * MIN, now);
    assert_eq!(warming::tick(&env.state, now).await, 0);
    running.status.lock().unwrap().context_tokens = 120_000;
    running.status.lock().unwrap().working = true;
    assert_eq!(warming::tick(&env.state, now).await, 0);
    running.status.lock().unwrap().working = false;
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
