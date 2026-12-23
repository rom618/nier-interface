mod common;
use async_trait::async_trait;
use nier::services::ccflare::Ccflare;
use nier::services::usage::JsonApi;
use nier::services::{warming, workers};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MIN: i64 = 60_000;
const DAY: i64 = 86_400_000;
const DAY0: i64 = 1_796_169_600_000;

struct FakeCcflare {
    calls: Mutex<Vec<String>>,
    used7d: Mutex<f64>,
    fail: Mutex<bool>,
    day: Mutex<(f64, f64)>,
}

impl FakeCcflare {
    fn new() -> Arc<Self> {
        Arc::new(Self { calls: Mutex::new(Vec::new()), used7d: Mutex::new(40.0), fail: Mutex::new(false), day: Mutex::new((2.5, 1.2)) })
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
            let days: Vec<Value> = (0..7).map(|i| json!({"ts": DAY0 + i * DAY, "accountPct": i as f64, "costEur": i as f64 * 0.5})).collect();
            return Ok(json!({"families": {
                "claude": {"days": days, "pool": {"live": 1, "total": 2, "banked": 6, "onCredits": 0}, "forecast": {"leftAccounts": 3.9, "dryAt": null, "shortfallPct": 0, "holdsWithBanked": false, "nextWeek": {"needed": 7.6, "have": 5.5}}, "caps": []},
                "codex": {"days": days, "pool": {"live": 1, "total": 2, "banked": 1, "onCredits": 1}, "forecast": {"leftAccounts": 0, "dryAt": 1_796_644_800_000_i64, "shortfallPct": 73.7, "holdsWithBanked": false, "nextWeek": null}, "caps": []}
            }, "sizes": {}}));
        }
        if path.starts_with("/api/conversations/list?") {
            let ids = path.split("ids=").nth(1).unwrap_or("");
            let from: i64 = path.split("from=").nth(1).and_then(|x| x.split('&').next()).and_then(|x| x.parse().ok()).unwrap_or(0);
            let quiet_day = (0..6).any(|i| from == DAY0 + i * DAY);
            let (day_pct, day_eur) = *self.day.lock().unwrap();
            let items: Vec<Value> = ids.split(',').filter(|id| *id == "session-nier-1" && !quiet_day).map(|id| json!({"id": id, "turns": 3, "accountPct": day_pct, "costEur": day_eur, "models": ["claude-haiku-5-5", "claude-opus-5-5"]})).collect();
            return Ok(json!({"items": items, "nextCursor": null, "total": items.len()}));
        }
        if path.starts_with("/api/requests/list?conversationId=session-nier-1&") {
            let totals = if path.contains("models=claude-opus-5-5&") { json!({"accountPct": 2.0, "costEur": 1.0}) } else { json!({"accountPct": 0.5, "costEur": 0.2}) };
            return Ok(json!({"items": [], "total": 1, "totals": totals}));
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
    env.call("GET", "/api/usage", None).await;
    assert!(env.state.usage.limits(nier::db::now_ms()).await.is_ok());
    assert_eq!(fake.calls.lock().unwrap().len(), 2, "the header, the warm-up guard and Stats share one cached read of /api/me/bar and /api/me/usage");
}

fn calls_since(fake: &FakeCcflare, from: usize) -> Vec<String> {
    fake.calls.lock().unwrap()[from..].to_vec()
}

#[tokio::test]
async fn stats_price_each_topic_by_family_and_day_then_fill_in_the_model_split_from_a_cache() {
    let (mut env, fake) = ccflare_env().await;
    let thread = worked_topic(&env, "job").await;
    let topic: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO warmups (thread_id, topic_id, session_id, ts, ok, cache_read, input, output) VALUES (?, ?, 'session-nier-1', 1, 1, 120000, 5, 4)").bind(thread).bind(topic).execute(&env.state.pool).await.unwrap();
    let quiet = env.new_thread("quiet").await;
    sqlx::query("INSERT INTO workers (thread_id, engine, session_id, tmux_name, token_hash, state, started, last_activity) VALUES (?, 'fake', 'session-last-month', 'x', 'h', 'dead', 1, 1)").bind(quiet).execute(&env.state.pool).await.unwrap();

    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!((s.as_u16(), v["model"].as_str()), (200, Some("pool")), "{v}");
    let pool = &v["pool"];
    assert_eq!(pool["week_start_ms"].as_i64(), Some(DAY0 + 5 * DAY));
    assert_eq!(pool["topics"].as_array().unwrap().len(), 1, "a topic with no conversation is left out: {pool}");
    let row = &pool["topics"][0];
    assert_eq!((row["family"].as_str(), row["name"].as_str(), row["account_pct"].as_f64(), row["eur"].as_f64(), row["conversations"].as_i64()), (Some("claude"), Some("job"), Some(2.5), Some(1.2), Some(1)));
    let warm = row["warm_eur"].as_f64().unwrap();
    assert!(warm > 0.0 && warm < 1.2, "{warm}");
    assert_eq!((row["models"].clone(), pool["pending"].as_bool()), (Value::Null, Some(true)), "two models: plain bar until the split is read");
    assert_eq!(pool["day_topics"], json!([{"family": "claude", "ts": DAY0 + 6 * DAY, "name": "job", "account_pct": 2.5, "eur": 1.2}]));
    let cold = calls_since(&fake, 0);
    let lists: Vec<&String> = cold.iter().filter(|c| c.starts_with("/api/conversations/list")).collect();
    assert_eq!(lists.len(), 7, "one list call per day: {cold:?}");
    for (i, l) in lists.iter().enumerate() {
        assert!(l.starts_with(&format!("/api/conversations/list?from={}&", DAY0 + i as i64 * DAY)) && l.ends_with("ids=session-nier-1"), "{l}");
    }
    assert!(!cold.iter().any(|c| c.contains("session-last-month")), "a session idle since before the window is not sent");

    for _ in 0..200 {
        if calls_since(&fake, 0).iter().filter(|c| c.starts_with("/api/requests/list")).count() == 2 && sqlx::query_scalar::<_, i64>("SELECT count(*) FROM ccflare_costs WHERE kind = 'model'").fetch_one(&env.state.pool).await.unwrap() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let models: Vec<String> = calls_since(&fake, 0).into_iter().filter(|c| c.starts_with("/api/requests/list")).collect();
    assert_eq!(models.len(), 2, "one call per model of the conversation: {models:?}");
    assert!(models.iter().all(|c| c.contains(&format!("&from={}&", DAY0 + 5 * DAY)) && c.ends_with("&limit=1")), "{models:?}");

    let before = fake.calls.lock().unwrap().len();
    let (_, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(v["pool"]["pending"].as_bool(), Some(false));
    assert_eq!(v["pool"]["topics"][0]["models"], json!([{"model": "opus", "account_pct": 2.0, "eur": 1.0}, {"model": "haiku", "account_pct": 0.5, "eur": 0.2}]));
    assert_eq!(calls_since(&fake, before), Vec::<String>::new(), "warm: past days, the model split and the pool are all cached");

    env.state.usage = Arc::new(Ccflare::new(fake.clone()));
    let before = fake.calls.lock().unwrap().len();
    let (_, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(v["pool"]["topics"][0]["models"][0]["model"].as_str(), Some("opus"));
    assert_eq!(calls_since(&fake, before), ["/api/me/bar", "/api/me/usage"], "after a restart the days and the split come from the database");
}

#[tokio::test]
async fn a_past_day_is_repriced_once_an_hour_not_frozen_after_its_first_read() {
    let (env, fake) = ccflare_env().await;
    let thread = worked_topic(&env, "poste").await;
    let topic: i64 = sqlx::query_scalar("SELECT topic_id FROM threads WHERE id = ?").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO warmups (thread_id, topic_id, session_id, ts, ok, cache_read, input, output) VALUES (?, ?, 'session-nier-1', 1, 1, 120000, 5, 4)").bind(thread).bind(topic).execute(&env.state.pool).await.unwrap();
    let day = DAY0 + 6 * DAY;
    let fetched = day + DAY + 10 * 60 * MIN;
    sqlx::query("INSERT INTO ccflare_costs (kind, conversation, part, window_start, account_pct, eur, models, version, fetched_at) VALUES ('day', 'session-nier-1', '', ?, 0.130362, 0.054150, 'claude-opus-5-5', 0, ?)").bind(day).bind(fetched).execute(&env.state.pool).await.unwrap();
    *fake.day.lock().unwrap() = (0.146639, 0.060912);
    let pct = |v: &nier::services::usage::StatsView| match v {
        nier::services::usage::StatsView::Pool { pool } => pool.day_topics.iter().find(|d| d.ts == day && d.name == "poste").map(|d| d.account_pct),
        _ => None,
    };
    let within = env.state.usage.stats(&env.state, fetched + 30 * MIN).await.unwrap();
    assert_eq!(pct(&within), Some(0.130362), "no refetch within the hour");
    let later = env.state.usage.stats(&env.state, fetched + 11 * 60 * MIN).await.unwrap();
    assert_eq!(pct(&later), Some(0.146639), "a past day older than an hour is read again");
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
            let s = running.status_for_tests();
            s.session_id.is_some() && !s.working
        };
        if ready {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    running.status_for_tests().context_tokens = 120_000;
    running
}

fn set_idle(running: &workers::Running, idle_ms: i64, now: i64) {
    let mut s = running.status_for_tests();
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
