mod common;
use async_trait::async_trait;
use nier::services::stats::AetherApi;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct FakeAether {
    calls: Mutex<Vec<String>>,
    fail: bool,
}

#[async_trait]
impl AetherApi for FakeAether {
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
        if path.starts_with("/api/agent/ledger") {
            return Ok(json!({"accounts": [
                {"account": "Rom", "billing": {"priceEur": 21.6}, "month": {"key": "2026-11-17", "start": 0, "end": 4_000_000_000_000_i64, "days": 30, "capacityPoints": 400.0, "usedPoints": 200.0, "outsidePoints": 1.5, "bonusPoints": 100.0, "unusedPoints": 2.0}, "runningWindow": {"usedPct": 80, "resetAt": 4_000_000_000_000_i64}},
                {"account": "Rom Ciel", "billing": {"priceEur": 21.6}, "month": {"key": "2026-11-27", "days": 30, "capacityPoints": 400.0, "usedPoints": 10.0, "outsidePoints": 0, "bonusPoints": 0, "unusedPoints": 0, "end": 4_000_000_000_000_i64}, "runningWindow": {"usedPct": 5, "resetAt": 4_000_000_000_000_i64}}
            ]}));
        }
        Ok(json!({"sessions": [
            {"sessionId": "session-nier-1", "points": 10.0, "accounts": ["Rom"], "byModel": {"opus": {"points": 0}, "sonnet": {"points": 4.0}, "haiku": {"points": 6.0}, "other": {"points": 0}}},
            {"sessionId": "unknown-zero", "points": 0, "accounts": [], "byModel": {}}
        ]}))
    }
}

#[tokio::test]
async fn usage_and_stats_group_aether_points_by_topic_with_warmup_share() {
    let mut env = common::env().await;
    let fake = Arc::new(FakeAether { calls: Mutex::new(Vec::new()), fail: false });
    env.state.aether = fake.clone();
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
    assert_eq!(s, 200);
    assert_eq!(usage[0]["name"], "Rom");
    let labels: Vec<_> = usage[0]["rows"].as_array().unwrap().iter().map(|r| r["l"].as_str().unwrap()).collect();
    assert_eq!(labels, ["5h", "7d", "month"]);
    assert_eq!(usage[0]["rows"][0]["p"], 33.0);
    assert_eq!(usage[0]["rows"][1]["p"], 97.0);
    assert_eq!(usage[0]["rows"][2]["p"], 50.0);
    let ciel: Vec<_> = usage[1]["rows"].as_array().unwrap().iter().map(|r| r["l"].as_str().unwrap()).collect();
    assert_eq!(ciel, ["7d", "month"]);
    assert_eq!(usage[1]["rows"][0]["p"], 5.0);

    let (s, stats) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 200);
    let rom = &stats[0];
    assert_eq!((rom["label"].as_str(), rom["counter"].as_f64(), rom["outside"].as_f64(), rom["bonus"].as_f64(), rom["price_eur"].as_f64()), (Some("Rom"), Some(200.0), Some(1.5), Some(100.0), Some(21.6)));
    assert_eq!(rom["topics"].as_array().unwrap().len(), 1);
    let row = &rom["topics"][0];
    assert_eq!(row["name"], "job");
    assert_eq!(row["points"], 10.0);
    assert_eq!(row["models"], json!([0.0, 4.0, 6.0]));
    let warm = row["warm_points"].as_f64().unwrap();
    assert!(warm > 9.9 && warm < 10.0, "{warm}");
    assert!(stats[1]["topics"].as_array().unwrap().is_empty());
    let calls = fake.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|c| c.starts_with("/api/agent/usage/sessions?ids=session-nier-1&from=")));
}

#[tokio::test]
async fn aether_failure_is_an_error_not_an_empty_answer() {
    let mut env = common::env().await;
    env.state.aether = Arc::new(FakeAether { calls: Mutex::new(Vec::new()), fail: true });
    let (s, v) = env.call("GET", "/api/stats", None).await;
    assert_eq!(s, 500);
    assert!(v["error"].as_str().unwrap().contains("aether"));
}
