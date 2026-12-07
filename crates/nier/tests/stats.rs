mod common;
use async_trait::async_trait;
use nier::services::stats::Aether;
use nier::services::usage::JsonApi;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct FakeAether {
    calls: Mutex<Vec<String>>,
    fail: bool,
    points: f64,
    requests: i64,
    split: bool,
}

#[async_trait]
impl JsonApi for FakeAether {
    async fn get(&self, path: &str) -> Result<Value, String> {
        self.calls.lock().unwrap().push(path.to_string());
        if self.fail {
            return Err("aether answered 500".into());
        }
        if path == "/api/statusline" {
            return Ok(json!({"pool": {"accounts": [
                {"name": "Rom", "fiveHour": {"usedPct": 33.04, "resetAt": "2026-11-30T11:20:00.000Z"}, "sevenDay": {"usedPct": 97, "resetAt": "2026-11-30T22:00:00.000Z"}}
            ]}}));
        }
        if path.starts_with("/api/agent/usage/totals?account=Rom&") {
            return Ok(json!({"accounts": [{"account": "Rom", "outsideAether": {"points": 4.0}}]}));
        }
        if path.starts_with("/api/agent/ledger") {
            return Ok(json!({"accounts": [
                {"account": "Rom", "billing": {"priceEur": 21.6}, "month": {"key": "2026-11-17", "start": 0, "end": 4_000_000_000_000_i64, "days": 30, "capacityPoints": 400.0, "usedPoints": 200.0, "outsidePoints": 1.5, "bonusPoints": 100.0, "unusedPoints": 2.0}, "runningWindow": {"usedPct": 80, "resetAt": 4_000_000_000_000_i64}},
                {"account": "Rom Ciel", "billing": {"priceEur": 21.6}, "month": {"key": "2026-11-27", "days": 30, "capacityPoints": 400.0, "usedPoints": 10.0, "outsidePoints": 0, "bonusPoints": 0, "unusedPoints": 0, "end": 4_000_000_000_000_i64}, "runningWindow": {"usedPct": 5, "resetAt": 4_000_000_000_000_i64}}
            ]}));
        }
        if self.split {
            return Ok(json!({"sessions": [
                {"sessionId": "session-nier-1", "points": 10.0, "requests": 9, "accounts": ["Rom", "Rom Ciel"], "byModel": {"opus": {"points": 10.0}}, "byAccount": [
                    {"account": "Rom", "points": 3.0, "byModel": {"opus": {"points": 3.0}}},
                    {"account": "Rom Ciel", "points": 7.0, "byModel": {"opus": {"points": 7.0}}}
                ]}
            ]}));
        }
        Ok(json!({"sessions": [
            {"sessionId": "session-nier-1", "points": self.points, "requests": self.requests, "accounts": ["Rom"], "byModel": {"opus": {"points": 0}, "sonnet": {"points": 4.0}, "haiku": {"points": 6.0}, "other": {"points": 0}}},
            {"sessionId": "unknown-zero", "points": 0, "accounts": [], "byModel": {}}
        ]}))
    }
}

#[tokio::test]
async fn usage_and_stats_group_aether_points_by_topic_with_warmup_share() {
    let mut env = common::env().await;
    let fake = Arc::new(FakeAether { calls: Mutex::new(Vec::new()), fail: false, points: 10.0, requests: 5, split: false });
    env.state.usage = Arc::new(Aether::new(fake.clone()));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    for _ in 0..100 {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE kind = 'usage'").fetch_one(&env.state.pool).await.unwrap();
        if n >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    sqlx::query("INSERT INTO warmups (thread_id, topic_id, session_id, ts, ok, cache_read, input, output) VALUES (?, ?, 'session-nier-1', 1, 1, 120000, 5, 4)").bind(thread).bind(t["id"].as_i64().unwrap()).execute(&env.state.pool).await.unwrap();

    let (s, usage) = env.call("GET", "/api/usage", None).await;
    assert_eq!((s.as_u16(), usage["model"].as_str()), (200, Some("accounts")));
    let usage = &usage["accounts"];
    assert_eq!(usage[0]["name"], "Rom");
    let labels: Vec<_> = usage[0]["rows"].as_array().unwrap().iter().map(|r| r["l"].as_str().unwrap()).collect();
    assert_eq!(labels, ["5h", "7d", "month"]);
    assert_eq!(usage[0]["rows"][2]["p"], 50.0);
    assert_eq!(usage[0]["rows"][0]["p"], 33.0);
    assert_eq!(usage[0]["rows"][1]["p"], 97.0);
    let ciel: Vec<_> = usage[1]["rows"].as_array().unwrap().iter().map(|r| r["l"].as_str().unwrap()).collect();
    assert_eq!(ciel, ["7d", "month"]);
    assert_eq!(usage[1]["rows"][0]["p"], 5.0);

    let (s, stats) = env.call("GET", "/api/stats", None).await;
    assert_eq!((s.as_u16(), stats["model"].as_str()), (200, Some("accounts")));
    let stats = &stats["accounts"];
    let rom = &stats[0];
    assert_eq!((rom["label"].as_str(), rom["counter"].as_f64(), rom["outside"].as_f64(), rom["bonus"].as_f64(), rom["price_eur"].as_f64()), (Some("Rom"), Some(80.0), Some(70.0), Some(100.0), Some(21.6)));
    assert_eq!((rom["month_used"].as_f64(), rom["month_end_ms"].as_i64()), (Some(200.0), Some(4_000_000_000_000)));
    assert_eq!((rom["outside_other"].as_f64(), stats[1]["outside_other"].as_f64()), (Some(4.0), Some(0.0)));
    assert_eq!(rom["topics"].as_array().unwrap().len(), 1);
    let row = &rom["topics"][0];
    assert_eq!(row["name"], "job");
    assert_eq!(row["points"], 10.0);
    assert_eq!(row["models"], json!([0.0, 4.0, 6.0]));
    let warm = row["warm_points"].as_f64().unwrap();
    assert!(warm > 9.8 && warm < 9.9, "{warm}");
    assert!(stats[1]["topics"].as_array().unwrap().is_empty());
    let calls = fake.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|c| c.starts_with("/api/agent/usage/sessions?ids=session-nier-1&from=")));
}

#[tokio::test]
async fn aether_failure_is_an_error_not_an_empty_answer() {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Aether::new(Arc::new(FakeAether { calls: Mutex::new(Vec::new()), fail: true, points: 0.0, requests: 0, split: false })));
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 500);
    assert!(v["error"].as_str().unwrap().contains("aether"));
}

#[tokio::test]
async fn a_topic_whose_calls_aether_has_not_attributed_points_to_yet_is_listed_with_zero() {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Aether::new(Arc::new(FakeAether { calls: Mutex::new(Vec::new()), fail: false, points: 0.0, requests: 4, split: false })));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "fresh", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    sqlx::query("UPDATE workers SET session_id = 'session-nier-1' WHERE thread_id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (s, stats) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200);
    let topics = stats["accounts"][0]["topics"].as_array().unwrap();
    assert_eq!(topics.len(), 1, "{stats}");
    assert_eq!((topics[0]["name"].as_str(), topics[0]["points"].as_f64()), (Some("fresh"), Some(0.0)));

    let mut env = common::env().await;
    env.state.usage = Arc::new(Aether::new(Arc::new(FakeAether { calls: Mutex::new(Vec::new()), fail: false, points: 0.0, requests: 0, split: false })));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "silent", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    sqlx::query("UPDATE workers SET session_id = 'session-nier-1' WHERE thread_id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (_, stats) = env.call("GET", "/api/stats", None).await;
    assert!(stats["accounts"][0]["topics"].as_array().unwrap().is_empty());
}

struct AccountsAether {
    calls: Mutex<Vec<String>>,
    route: Mutex<Option<Value>>,
}

#[async_trait]
impl JsonApi for AccountsAether {
    async fn get(&self, path: &str) -> Result<Value, String> {
        self.calls.lock().unwrap().push(path.to_string());
        if path.starts_with("/api/agent/usage/route") {
            return match self.route.lock().unwrap().clone() {
                Some(v) => Ok(v),
                None => Err("aether answered 404".into()),
            };
        }
        let from: i64 = path.rsplit("from=").next().unwrap().parse().unwrap();
        let accounts = if from < chrono_now() - 3_600_000 * 24 { json!(["Rom", "Rom Ciel"]) } else { json!(["Rom Ciel"]) };
        Ok(json!({"sessions": [{"sessionId": "session-nier-1", "points": 1.0, "requests": 4, "lastAt": chrono_now() - 5000, "accounts": accounts}]}))
    }
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

#[tokio::test]
async fn thread_accounts_name_the_account_of_the_latest_request_and_are_cached() {
    let mut env = common::env().await;
    let fake = Arc::new(AccountsAether { calls: Mutex::new(Vec::new()), route: Mutex::new(None) });
    env.state.usage = Arc::new(Aether::new(fake.clone()));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    let (s, list) = env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(list[0]["thread_id"], thread);
    assert_eq!(list[0]["account"], "Rom Ciel");
    let calls = fake.calls.lock().unwrap().len();
    assert_eq!(calls, 3);
    env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(fake.calls.lock().unwrap().len(), calls);
}

#[tokio::test]
async fn thread_accounts_carry_the_next_account_and_reason_and_survive_a_route_failure() {
    let mut env = common::env().await;
    let fake = Arc::new(AccountsAether { calls: Mutex::new(Vec::new()), route: Mutex::new(None) });
    env.state.usage = Arc::new(Aether::new(fake.clone()));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    let (s, list) = env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(s, 200, "{list}");
    assert_eq!(list[0]["account"], "Rom Ciel");
    assert!(list[0]["next"].is_null() && list[0]["reason"].is_null());

    *fake.route.lock().unwrap() = Some(json!({"now": 1, "sessions": [
        {"session": "session-nier-1", "current": "Rom Ciel", "lastRequestAt": 5, "sticky": false, "next": "Rom", "reason": "current_limited", "stickyUntil": null}
    ]}));
    env.state.accounts.expire_routes();
    let (s, list) = env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!(s, 200, "{list}");
    assert_eq!((list[0]["account"].as_str(), list[0]["next"].as_str(), list[0]["reason"].as_str()), (Some("Rom Ciel"), Some("Rom"), Some("current_limited")));
    let route_calls: Vec<String> = fake.calls.lock().unwrap().iter().filter(|c| c.starts_with("/api/agent/usage/route")).cloned().collect();
    assert_eq!(route_calls.last().unwrap(), "/api/agent/usage/route?sessions=session-nier-1");
}

#[tokio::test]
async fn a_session_that_moved_accounts_counts_its_points_on_each_account() {
    let mut env = common::env().await;
    env.state.usage = Arc::new(Aether::new(Arc::new(FakeAether { calls: Mutex::new(Vec::new()), fail: false, points: 0.0, requests: 0, split: true })));
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "moved", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    sqlx::query("UPDATE workers SET session_id = 'session-nier-1' WHERE thread_id = ?").bind(thread).execute(&env.state.pool).await.unwrap();
    let (_, stats) = env.call("GET", "/api/stats", None).await;
    let stats = &stats["accounts"];
    assert_eq!(stats[0]["topics"][0]["points"].as_f64(), Some(3.0), "{stats}");
    assert_eq!(stats[1]["topics"][0]["points"].as_f64(), Some(7.0), "{stats}");
    assert_eq!(stats[1]["outside"].as_f64(), Some(0.0));
}

#[tokio::test]
async fn without_a_usage_source_usage_and_stats_answer_none() {
    let env = common::env_with(|c| c.usage = nier::config::UsageConfig::None).await;
    let t = env.new_thread("job").await;
    for path in ["/api/usage", "/api/stats"] {
        let (s, v) = env.call("GET", path, None).await;
        assert_eq!((s.as_u16(), v), (200, json!({"model": "none"})), "{path}");
    }
    let (s, v) = env.call("GET", "/api/accounts/threads", None).await;
    assert_eq!((s.as_u16(), v), (200, json!([])));
    let (s, v) = env.call("POST", &format!("/api/threads/{t}/command"), Some(json!({"name": "cost"}))).await;
    assert_eq!((s.as_u16(), v["note"].as_str()), (200, Some("The cost is not available right now")), "{v}");
}
