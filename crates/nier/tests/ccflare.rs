mod common;
use async_trait::async_trait;
use nier::services::ccflare::Ccflare;
use nier::services::usage::JsonApi;
use nier::services::{warming, workers};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MIN: i64 = 60_000;

struct FakeCcflare {
    calls: Mutex<Vec<String>>,
    used7d: Mutex<f64>,
    fail: Mutex<bool>,
}

impl FakeCcflare {
    fn new() -> Arc<Self> {
        Arc::new(Self { calls: Mutex::new(Vec::new()), used7d: Mutex::new(40.0), fail: Mutex::new(false) })
    }
}

#[async_trait]
impl JsonApi for FakeCcflare {
    async fn get(&self, path: &str) -> Result<Value, String> {
        self.calls.lock().unwrap().push(path.to_string());
        if *self.fail.lock().unwrap() {
            return Err("ccflare answered 502 Bad Gateway".into());
        }
        let used7d = *self.used7d.lock().unwrap();
        if path == "/api/me/bar" {
            return Ok(json!({"families": {
                "claude": {"todayPct": 7.7, "cap": null, "accounts": [
                    {"used5h": null, "used7d": used7d, "serving": true, "onCredits": false, "creditsPct": null, "blocking": [], "size": 1},
                    {"used5h": 100, "used7d": 14, "serving": false, "onCredits": false, "creditsPct": null, "blocking": ["5h"], "size": 0.25}
                ]},
                "codex": {"todayPct": 0, "cap": null, "accounts": [{"used5h": null, "used7d": 100, "serving": true, "onCredits": true, "creditsPct": 223.4, "blocking": [], "size": 1}]}
            }}));
        }
        if path == "/api/me/usage" {
            let days: Vec<Value> = (0..7).map(|i| json!({"ts": 1_796_169_600_000_i64 + i * 86_400_000, "accountPct": i as f64, "costEur": i as f64 * 0.5})).collect();
            return Ok(json!({"families": {
                "claude": {"days": days, "pool": {"live": 1, "total": 2, "banked": 6, "onCredits": 0}, "forecast": {"leftAccounts": 3.9, "dryAt": null, "shortfallPct": 0, "holdsWithBanked": false, "nextWeek": {"needed": 7.6, "have": 5.5}}, "caps": []},
                "codex": {"days": days, "pool": {"live": 1, "total": 2, "banked": 1, "onCredits": 1}, "forecast": {"leftAccounts": 0, "dryAt": 1_796_644_800_000_i64, "shortfallPct": 73.7, "holdsWithBanked": false, "nextWeek": null}, "caps": []}
            }, "sizes": {}}));
        }
        if path.starts_with("/api/conversations/list?") {
            let ids = path.split("ids=").nth(1).unwrap_or("");
            let items: Vec<Value> = ids.split(',').filter(|id| *id == "session-nier-1").map(|id| json!({"id": id, "turns": 3, "accountPct": 2.5, "costEur": 1.2, "models": ["claude-opus-5-5"]})).collect();
            return Ok(json!({"items": items, "nextCursor": null, "total": items.len()}));
        }
        Err(format!("not served: {path}"))
    }
}

async fn ccflare_env() -> (common::Env, Arc<FakeCcflare>) {
    let mut env = common::env().await;
    let fake = FakeCcflare::new();
    env.state.usage = Arc::new(Ccflare::new(fake.clone()));
    (env, fake)
}

async fn worked_topic(env: &common::Env, name: &str) -> i64 {
    let thread = env.new_thread(name).await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    for _ in 0..100 {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE kind = 'usage'").fetch_one(&env.state.pool).await.unwrap();
        if n >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    thread
}

#[tokio::test]
async fn the_header_gauge_shows_the_pool_by_family_without_account_names() {
    let (env, fake) = ccflare_env().await;
    let (s, v) = env.call("GET", "/api/usage", None).await;
    assert_eq!((s.as_u16(), v["model"].as_str()), (200, Some("pool")), "{v}");
    let names: Vec<_> = v["families"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["claude", "codex"]);
    let claude = &v["families"][0];
    assert_eq!((claude["today_pct"].as_f64(), claude["today_eur"].as_f64(), claude["week_pct"].as_f64(), claude["week_eur"].as_f64()), (Some(7.7), Some(3.0), Some(11.0), Some(5.5)));
    assert_eq!((claude["serving"].as_i64(), claude["total"].as_i64(), claude["status"].as_str()), (Some(1), Some(2), Some("green")));
    assert_eq!((v["families"][1]["status"].as_str(), v["families"][1]["why"].as_str()), (Some("amber"), Some("the pool runs dry before the weekly reset")));
    assert!(!v.to_string().contains("used7d") && !v.to_string().contains("blocking"), "no per-account data leaves Nier: {v}");
    let (_, threads) = env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(threads, json!([]));
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn stats_price_each_topic_from_its_sessions_conversations_in_one_batched_call() {
    let (env, fake) = ccflare_env().await;
    let thread = worked_topic(&env, "job").await;
    let topic: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO warmups (thread_id, topic_id, session_id, ts, ok, cache_read, input, output) VALUES (?, ?, 'session-nier-1', 1, 1, 120000, 5, 4)").bind(thread).bind(topic).execute(&env.state.pool).await.unwrap();
    env.new_thread("quiet").await;
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!((s.as_u16(), v["model"].as_str()), (200, Some("pool")), "{v}");
    let pool = &v["pool"];
    assert_eq!(pool["conversations"].as_i64(), Some(1));
    assert_eq!(pool["topics"].as_array().unwrap().len(), 1, "a topic with no conversation is left out: {pool}");
    let row = &pool["topics"][0];
    assert_eq!((row["name"].as_str(), row["account_pct"].as_f64(), row["eur"].as_f64()), (Some("job"), Some(2.5), Some(1.2)));
    let warm = row["warm_eur"].as_f64().unwrap();
    assert!(warm > 0.0 && warm < 1.2, "{warm}");
    assert_eq!(pool["week_eur"].as_f64(), Some(11.0));
    assert!((pool["outside_eur"].as_f64().unwrap() - 9.8).abs() < 1e-9);
    let calls = fake.calls.lock().unwrap().clone();
    let lists: Vec<&String> = calls.iter().filter(|c| c.starts_with("/api/conversations/list")).collect();
    assert_eq!(lists.len(), 1, "{calls:?}");
    assert!(lists[0].contains("&to=") && lists[0].contains("from=") && lists[0].ends_with("ids=session-nier-1"), "{}", lists[0]);
    let week_start = pool["week_start_ms"].as_i64().unwrap();
    assert_eq!(week_start, 1_796_601_600_000_i64);
    assert!(lists[0].starts_with(&format!("/api/conversations/list?from={week_start}&")));
}

#[tokio::test]
async fn the_cost_command_names_the_share_of_an_account_and_euros() {
    let (env, _) = ccflare_env().await;
    let thread = worked_topic(&env, "job").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/command"), Some(json!({"name": "cost"}))).await;
    assert_eq!((s.as_u16(), v["note"].as_str()), (200, Some("This topic cost 2.5% of an account, 1.20 EUR over the last 35 days")), "{v}");
}

#[tokio::test]
async fn a_ccflare_failure_is_an_error_not_an_empty_answer() {
    let (env, fake) = ccflare_env().await;
    *fake.fail.lock().unwrap() = true;
    for path in ["/api/usage", "/api/stats"] {
        let (s, v) = env.call("GET", path, None).await;
        assert_eq!(s.as_u16(), 500, "{path}");
        assert!(v["error"].as_str().unwrap().contains("ccflare"), "{v}");
    }
}

async fn idle_worker(env: &common::Env) -> Arc<workers::Running> {
    let thread = worked_topic(env, "warm").await;
    let running = env.state.workers.get(thread).unwrap();
    for _ in 0..500 {
        let ready = {
            let s = running.status.lock().unwrap();
            s.session_id.is_some() && !s.working
        };
        if ready {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    running.status.lock().unwrap().context_tokens = 120_000;
    running
}

fn set_idle(running: &workers::Running, idle_ms: i64, now: i64) {
    let mut s = running.status.lock().unwrap();
    s.last_activity = now - idle_ms;
    s.last_growth = now - idle_ms;
    s.last_warm = 0;
}

fn answer_warmups(dir: std::path::PathBuf) {
    tokio::spawn(async move {
        loop {
            for e in std::fs::read_dir(&dir).into_iter().flatten().filter_map(|e| e.ok()) {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "request") {
                    let body: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_default()).unwrap_or_default();
                    let _ = std::fs::remove_file(&p);
                    let _ = std::fs::write(p.with_extension("answer"), json!({"id": body["id"], "ok": true, "cache_read": 120000, "input": 5, "output": 4}).to_string());
                }
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    });
}

#[tokio::test]
async fn the_ccflare_guard_warms_only_with_fresh_data_and_a_serving_account_under_90() {
    let (env, fake) = ccflare_env().await;
    answer_warmups(env.state.config.warm_dir.clone());
    let running = idle_worker(&env).await;
    let now = nier::db::now_ms();
    std::fs::write(&env.state.config.rate_limits_path, format!(r#"{{"five_hour":{{"used_percentage":1}},"seven_day":{{"used_percentage":1}},"updated_at":{}}}"#, now / 1000)).unwrap();

    *fake.used7d.lock().unwrap() = 95.0;
    set_idle(&running, 56 * MIN, now);
    assert_eq!(warming::tick(&env.state, now).await, 0, "the only serving claude account is at 95% of 7d");
    assert!(!warming::guards_ok(&env.state, now), "the rate-limits file is no fallback for ccflare");

    *fake.used7d.lock().unwrap() = 40.0;
    let later = now + 3 * MIN;
    set_idle(&running, 56 * MIN, later);
    assert_eq!(warming::tick(&env.state, later).await, 1);

    *fake.fail.lock().unwrap() = true;
    let stale = later + 16 * MIN;
    set_idle(&running, 56 * MIN, stale);
    assert_eq!(warming::tick(&env.state, stale).await, 0, "limits older than 15 minutes refuse");
    assert_eq!(env.sink.count_of(nier::services::bugs::BugKind::LimitsUnavailable), 1);
}
