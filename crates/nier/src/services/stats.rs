use crate::AppState;
use crate::db::warmups as q;
use crate::error::{ServiceError, ServiceResult};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use utoipa::ToSchema;

#[async_trait]
pub trait AetherApi: Send + Sync {
    async fn get(&self, path_and_query: &str) -> Result<Value, String>;
}

pub struct HttpAether {
    base: Option<String>,
    key_path: std::path::PathBuf,
    client: reqwest::Client,
}

impl HttpAether {
    pub fn new(base: Option<&str>, key_path: std::path::PathBuf) -> Self {
        Self { base: base.map(|b| b.trim_end_matches('/').to_string()), key_path, client: reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().expect("http client") }
    }
}

#[async_trait]
impl AetherApi for HttpAether {
    async fn get(&self, path_and_query: &str) -> Result<Value, String> {
        let base = self.base.as_deref().ok_or("NIER_AETHER_URL is not set")?;
        let key = std::fs::read_to_string(&self.key_path).map_err(|_| "no aether key".to_string())?;
        let res = self.client.get(format!("{base}{path_and_query}")).bearer_auth(key.trim()).send().await.map_err(|e| e.to_string())?;
        if !res.status().is_success() {
            return Err(format!("aether answered {}", res.status()));
        }
        res.json().await.map_err(|e| e.to_string())
    }
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UsageRow {
    pub l: String,
    pub p: f64,
    pub r: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UsageAccount {
    pub name: String,
    pub rows: Vec<UsageRow>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StatsTopicRow {
    pub name: String,
    pub points: f64,
    pub models: [f64; 3],
    pub warm_points: f64,
    pub cache_write_points: f64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StatsAccount {
    pub key: String,
    pub label: String,
    pub days: f64,
    pub counter: f64,
    pub outside: f64,
    pub outside_other: f64,
    pub week_start_ms: i64,
    pub week_reset_ms: i64,
    pub month_used: f64,
    pub bonus: f64,
    pub unused: f64,
    pub price_eur: f64,
    pub month_label: String,
    pub month_end_ms: i64,
    pub topics: Vec<StatsTopicRow>,
}

pub fn relative(ms: f64) -> String {
    let mins = (ms / 60_000.0).max(0.0) as i64;
    if mins >= 1440 { format!("{}d {}h", mins / 1440, (mins % 1440) / 60) } else if mins >= 60 { format!("{}h {}m", mins / 60, mins % 60) } else { format!("{mins}m") }
}

fn f(v: &Value, path: &str) -> f64 {
    v.pointer(path).and_then(Value::as_f64).unwrap_or(0.0)
}

async fn ledger(state: &AppState) -> ServiceResult<Value> {
    state.aether.get("/api/agent/ledger?month=current").await.map_err(|e| ServiceError::Internal(format!("aether: {e}")))
}

fn window_row(label: &str, w: Option<&Value>, now_ms: f64) -> Option<UsageRow> {
    let w = w?;
    let p = w.get("usedPct").and_then(Value::as_f64)?;
    let reset = w.get("resetAt").and_then(Value::as_str).and_then(crate::engine::claude_code::transcript::parse_timestamp_ms);
    Some(UsageRow { l: label.into(), p: (p * 10.0).round() / 10.0, r: reset.map(|r| relative(r as f64 - now_ms)).unwrap_or_default() })
}

pub async fn usage(state: &AppState, now_ms: f64) -> ServiceResult<Vec<UsageAccount>> {
    let ledger = ledger(state).await?;
    let statusline = state.aether.get("/api/statusline").await.ok();
    let live: Vec<Value> = statusline.as_ref().and_then(|s| s.pointer("/pool/accounts")).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for a in ledger.get("accounts").and_then(Value::as_array).cloned().unwrap_or_default() {
        let name = a.get("account").and_then(Value::as_str).unwrap_or("").to_string();
        let live_acc = live.iter().find(|l| l.get("name").and_then(Value::as_str) == Some(name.as_str()));
        let mut rows = Vec::new();
        rows.extend(window_row("5h", live_acc.and_then(|l| l.get("fiveHour")), now_ms));
        match window_row("7d", live_acc.and_then(|l| l.get("sevenDay")), now_ms) {
            Some(r) => rows.push(r),
            None => rows.push(UsageRow { l: "7d".into(), p: f(&a, "/runningWindow/usedPct"), r: relative(f(&a, "/runningWindow/resetAt") - now_ms) }),
        }
        let capacity = f(&a, "/month/capacityPoints");
        if capacity > 0.0 {
            rows.push(UsageRow { l: "month".into(), p: (f(&a, "/month/usedPoints") / capacity * 1000.0).round() / 10.0, r: relative(f(&a, "/month/end") - now_ms) });
        }
        out.push(UsageAccount { name, rows });
    }
    Ok(out)
}

pub const ACCOUNT_TTL_MS: i64 = 60_000;
const ACCOUNT_WINDOW_MS: i64 = 48 * 3_600_000;
const NARROW_MS: i64 = 60_000;

#[derive(Default)]
pub struct AccountCache {
    map: std::sync::Mutex<HashMap<String, (i64, Option<String>, Option<i64>)>>,
    routes: std::sync::Mutex<HashMap<String, (i64, RouteInfo)>>,
    pub limits: std::sync::Mutex<Option<(i64, Value)>>,
}

impl AccountCache {
    pub fn expire_routes(&self) {
        self.routes.lock().unwrap().clear();
    }
}

pub const ROUTE_TTL_MS: i64 = 30_000;
const ROUTE_IDS_MAX: usize = 50;
const ROUTE_REASONS: [&str; 5] = ["sticky", "current_limited", "sticky_expired", "new_session", "no_account"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RouteInfo {
    pub current: Option<String>,
    pub next: Option<String>,
    pub reason: Option<String>,
    pub sticky_until: Option<i64>,
}

pub fn parse_route(body: &Value) -> HashMap<String, RouteInfo> {
    let text = |s: &Value, k: &str| s.get(k).and_then(Value::as_str).map(str::to_string);
    let mut out = HashMap::new();
    for s in body.get("sessions").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = s.get("session").and_then(Value::as_str) else { continue };
        out.insert(
            id.to_string(),
            RouteInfo {
                current: text(s, "current"),
                next: text(s, "next"),
                reason: text(s, "reason").filter(|r| ROUTE_REASONS.contains(&r.as_str())),
                sticky_until: s.get("stickyUntil").and_then(Value::as_i64),
            },
        );
    }
    out
}

async fn routes_for(state: &AppState, ids: &[String], now: i64) -> HashMap<String, RouteInfo> {
    let stale: Vec<String> = {
        let cache = state.accounts.routes.lock().unwrap();
        let mut v: Vec<String> = ids.iter().filter(|s| cache.get(*s).is_none_or(|(at, _)| now - at >= ROUTE_TTL_MS)).cloned().collect();
        v.sort();
        v.dedup();
        v
    };
    let mut found: HashMap<String, RouteInfo> = HashMap::new();
    for chunk in stale.chunks(ROUTE_IDS_MAX) {
        if let Ok(body) = state.aether.get(&format!("/api/agent/usage/route?sessions={}", chunk.join(","))).await {
            found.extend(parse_route(&body));
        }
    }
    let mut cache = state.accounts.routes.lock().unwrap();
    for id in &stale {
        cache.insert(id.clone(), (now, found.get(id).cloned().unwrap_or_default()));
    }
    ids.iter().map(|id| (id.clone(), cache.get(id).map(|(_, r)| r.clone()).unwrap_or_default())).collect()
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ThreadAccount {
    pub thread_id: i64,
    pub account: Option<String>,
    pub last_at: Option<i64>,
    pub next: Option<String>,
    pub reason: Option<String>,
    pub sticky_until: Option<i64>,
}

#[derive(Debug, PartialEq)]
pub enum Served {
    One(String, Option<i64>),
    Several(i64),
    Nobody,
}

pub fn served_by(session: &Value) -> Served {
    if let Some(name) = session.get("currentAccount").and_then(Value::as_str) {
        return Served::One(name.to_string(), session.get("lastAt").and_then(Value::as_i64));
    }
    let names: Vec<&str> = session.get("accounts").and_then(Value::as_array).map(|v| v.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let last = session.get("lastAt").and_then(Value::as_i64);
    match (names.as_slice(), last) {
        ([], _) => Served::Nobody,
        ([one], _) => Served::One((*one).to_string(), last),
        (_, Some(at)) => Served::Several(at),
        (many, None) => Served::One(many[0].to_string(), None),
    }
}

async fn sessions_since(state: &AppState, ids: &[String], from: i64) -> Result<Vec<Value>, String> {
    let body = state.aether.get(&format!("/api/agent/usage/sessions?ids={}&from={from}", ids.join(","))).await?;
    Ok(body.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default())
}

pub async fn thread_accounts(state: &AppState, now: i64) -> ServiceResult<Vec<ThreadAccount>> {
    let rows = crate::db::workers::latest_sessions(&state.pool).await?;
    let stale: Vec<String> = {
        let cache = state.accounts.map.lock().unwrap();
        let mut ids: Vec<String> = rows.iter().filter(|(_, s)| cache.get(s).is_none_or(|(at, _, _)| now - at >= ACCOUNT_TTL_MS)).map(|(_, s)| s.clone()).collect();
        ids.sort();
        ids.dedup();
        ids
    };
    let mut found: HashMap<String, (Option<String>, Option<i64>)> = HashMap::new();
    for chunk in stale.chunks(100) {
        for s in sessions_since(state, chunk, now - ACCOUNT_WINDOW_MS).await.map_err(|e| ServiceError::Internal(format!("aether: {e}")))? {
            let Some(id) = s.get("sessionId").and_then(Value::as_str) else { continue };
            let result = match served_by(&s) {
                Served::One(name, last) => (Some(name), last),
                Served::Nobody => (None, None),
                Served::Several(at) => {
                    let narrow = sessions_since(state, &[id.to_string()], at - NARROW_MS).await.ok().and_then(|v| v.into_iter().next());
                    match narrow.map(|n| served_by(&n)) {
                        Some(Served::One(name, last)) => (Some(name), last.or(Some(at))),
                        _ => (None, Some(at)),
                    }
                }
            };
            found.insert(id.to_string(), result);
        }
    }
    {
        let mut cache = state.accounts.map.lock().unwrap();
        for id in &stale {
            let (account, last) = found.get(id).cloned().unwrap_or((None, None));
            cache.insert(id.clone(), (now, account, last));
        }
    }
    let session_ids: Vec<String> = rows.iter().map(|(_, s)| s.clone()).collect();
    let routes = routes_for(state, &session_ids, now).await;
    let cache = state.accounts.map.lock().unwrap();
    Ok(rows.into_iter().map(|(thread_id, s)| {
        let (_, account, last_at) = cache.get(&s).cloned().unwrap_or((0, None, None));
        let route = routes.get(&s).cloned().unwrap_or_default();
        ThreadAccount { thread_id, account: account.or(route.current), last_at, next: route.next, reason: route.reason, sticky_until: route.sticky_until }
    }).collect())
}

pub fn has_usage(session: &Value) -> bool {
    f(session, "/points") > 0.0 || f(session, "/requests") > 0.0
}

pub fn token_weight(input: i64, cache_write: i64, cache_read: i64, output: i64) -> f64 {
    input as f64 + cache_write as f64 * 1.19 + cache_read as f64 * 0.026 + output as f64 * 5.65
}

pub async fn topic_points(state: &AppState, topic_id: i64) -> ServiceResult<f64> {
    let mut ids: Vec<String> = q::sessions_by_topic(&state.pool, crate::db::now_ms() - 35 * 86_400_000).await?.into_iter().filter(|(t, _)| *t == topic_id).map(|(_, s)| s).collect();
    ids.sort();
    ids.dedup();
    let from = (crate::db::now_ms()) - 35 * 86_400_000;
    let mut total = 0.0;
    for chunk in ids.chunks(100) {
        let path = format!("/api/agent/usage/sessions?ids={}&from={from}", chunk.join(","));
        let body = state.aether.get(&path).await.map_err(|e| ServiceError::Internal(format!("aether: {e}")))?;
        for s in body.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default() {
            total += f(&s, "/points");
        }
    }
    Ok(total)
}

fn account_share(s: &Value, label: &str) -> Option<(f64, [f64; 3])> {
    let models = |v: &Value| [f(v, "/byModel/opus/points"), f(v, "/byModel/sonnet/points"), f(v, "/byModel/haiku/points")];
    if let Some(list) = s.get("byAccount").and_then(Value::as_array) {
        let a = list.iter().find(|a| a.get("account").and_then(Value::as_str) == Some(label))?;
        return Some((f(a, "/points"), models(a)));
    }
    let first = s.get("accounts").and_then(Value::as_array).and_then(|v| v.first()).and_then(Value::as_str);
    (first == Some(label)).then(|| (f(s, "/points"), models(s)))
}

pub async fn stats(state: &AppState, now_ms: f64) -> ServiceResult<Vec<StatsAccount>> {
    let ledger = ledger(state).await?;
    let accounts = ledger.get("accounts").and_then(Value::as_array).cloned().unwrap_or_default();
    let week_ms = 7.0 * 86_400_000.0;
    let starts: Vec<i64> = accounts.iter().map(|a| a.pointer("/runningWindow/start").and_then(Value::as_f64).unwrap_or(now_ms - week_ms) as i64).collect();
    let since = starts.iter().copied().min().unwrap_or(now_ms as i64 - week_ms as i64);
    let topics: HashMap<i64, String> = crate::db::topics::list_topics(&state.pool).await?.into_iter().map(|t| (t.id, t.name)).collect();
    let by_topic = q::sessions_by_topic(&state.pool, since).await?;
    let mut session_ids: Vec<String> = by_topic.iter().map(|(_, s)| s.clone()).collect();
    session_ids.sort();
    session_ids.dedup();
    let real: HashMap<String, (f64, f64)> = {
        let mut m: HashMap<String, (f64, f64)> = HashMap::new();
        for r in q::real_usage_by_session(&state.pool).await? {
            let e = m.entry(r.session_id.clone()).or_insert((0.0, 0.0));
            e.0 += token_weight(r.input, r.cache_write, r.cache_read, r.output);
            e.1 += token_weight(0, r.cache_write, 0, 0);
        }
        m
    };
    let warm: HashMap<String, f64> = q::warm_usage_by_session(&state.pool).await?.into_iter().map(|r| (r.session_id, token_weight(r.input, 0, r.cache_read, r.output))).collect();
    let topic_of_session: HashMap<&String, i64> = by_topic.iter().map(|(t, s)| (s, *t)).collect();
    let mut by_start: HashMap<i64, HashMap<String, Value>> = HashMap::new();
    for start in &starts {
        if by_start.contains_key(start) {
            continue;
        }
        let mut info = HashMap::new();
        for chunk in session_ids.chunks(200) {
            let path = format!("/api/agent/usage/sessions?ids={}&from={start}", chunk.join(","));
            let body = state.aether.get(&path).await.map_err(|e| ServiceError::Internal(format!("aether: {e}")))?;
            for s in body.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default() {
                if let Some(id) = s.get("sessionId").and_then(Value::as_str) {
                    info.insert(id.to_string(), s.clone());
                }
            }
        }
        by_start.insert(*start, info);
    }
    let mut out = Vec::new();
    for (a, start) in accounts.iter().zip(&starts) {
        let label = a.get("account").and_then(Value::as_str).unwrap_or("").to_string();
        let mut rows: HashMap<String, StatsTopicRow> = HashMap::new();
        for (id, s) in by_start.get(start).into_iter().flatten() {
            if !has_usage(s) {
                continue;
            }
            let Some((points, models)) = account_share(s, &label) else { continue };
            let Some(topic) = topic_of_session.get(id).and_then(|t| topics.get(t)) else { continue };
            let (real_w, cw_w) = real.get(id).copied().unwrap_or((0.0, 0.0));
            let warm_w = warm.get(id).copied().unwrap_or(0.0);
            let total_w = real_w + warm_w;
            let row = rows.entry(topic.clone()).or_insert(StatsTopicRow { name: topic.clone(), points: 0.0, models: [0.0; 3], warm_points: 0.0, cache_write_points: 0.0 });
            row.points += points;
            for (m, add) in row.models.iter_mut().zip(models) {
                *m += add;
            }
            if total_w > 0.0 {
                row.warm_points += points * warm_w / total_w;
                row.cache_write_points += points * cw_w / total_w;
            }
        }
        let mut topics_out: Vec<StatsTopicRow> = rows.into_values().collect();
        topics_out.sort_by(|x, y| y.points.partial_cmp(&x.points).unwrap_or(std::cmp::Ordering::Equal));
        let week = f(a, "/runningWindow/usedPct");
        let nier: f64 = topics_out.iter().map(|t| t.points).sum();
        let outside = (week - nier).max(0.0);
        let totals = state.aether.get(&format!("/api/agent/usage/totals?account={}&from={start}", label.replace(' ', "%20"))).await.ok();
        let not_aether = totals.as_ref().and_then(|t| t.get("accounts")?.as_array()?.iter().find(|x| x.get("account").and_then(Value::as_str) == Some(label.as_str())).cloned()).map(|x| f(&x, "/outsideAether/points")).unwrap_or(0.0);
        out.push(StatsAccount {
            key: label.to_lowercase().replace(' ', "-"),
            label,
            days: f(a, "/month/days"),
            counter: week,
            outside,
            outside_other: not_aether.min(outside),
            week_start_ms: *start,
            week_reset_ms: f(a, "/runningWindow/resetAt") as i64,
            month_used: f(a, "/month/usedPoints"),
            bonus: f(a, "/month/bonusPoints"),
            unused: f(a, "/month/unusedPoints"),
            price_eur: f(a, "/billing/priceEur"),
            month_label: a.pointer("/month/key").and_then(Value::as_str).unwrap_or("").to_string(),
            month_end_ms: f(a, "/month/end") as i64,
            topics: topics_out,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn aether_is_off_without_a_url() {
        let off = HttpAether::new(None, std::path::PathBuf::from("/nonexistent"));
        assert_eq!(off.get("/api/statusline").await.unwrap_err(), "NIER_AETHER_URL is not set");
    }

    #[test]
    fn relative_time_text() {
        assert_eq!(relative(-5.0), "0m");
        assert_eq!(relative(90.0 * 60_000.0), "1h 30m");
        assert_eq!(relative((3.0 * 1440.0 + 5.0 * 60.0) * 60_000.0), "3d 5h");
    }

    #[test]
    fn a_session_with_requests_counts_before_aether_attributes_points_to_it() {
        assert!(has_usage(&serde_json::json!({"points": 0, "requests": 3})));
        assert!(has_usage(&serde_json::json!({"points": 1.5})));
        assert!(!has_usage(&serde_json::json!({"points": 0, "requests": 0, "accounts": []})));
        assert!(!has_usage(&serde_json::json!({})));
    }

    #[test]
    fn token_weights_follow_the_measured_meter() {
        assert_eq!(token_weight(100, 0, 0, 0), 100.0);
        assert!((token_weight(0, 100, 0, 0) - 119.0).abs() < 1e-9);
        assert!((token_weight(0, 0, 1000, 0) - 26.0).abs() < 1e-9);
        assert!((token_weight(0, 0, 0, 100) - 565.0).abs() < 1e-9);
    }
}

#[cfg(test)]
mod account_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn served_by_reads_the_account_list_and_last_request() {
        assert_eq!(served_by(&json!({"accounts": ["Rom"], "lastAt": 5})), Served::One("Rom".into(), Some(5)));
        assert_eq!(served_by(&json!({"accounts": ["Rom", "Rom Ciel"], "lastAt": 9})), Served::Several(9));
        assert_eq!(served_by(&json!({"accounts": []})), Served::Nobody);
        assert_eq!(served_by(&json!({"accounts": ["A", "B"]})), Served::One("A".into(), None));
        assert_eq!(served_by(&json!({"accounts": ["A", "B"], "currentAccount": "B", "lastAt": 3})), Served::One("B".into(), Some(3)));
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_route_maps_each_reason_and_drops_unknown_ones() {
        let body = json!({"now": 1, "sessions": [
            {"session": "a", "current": "Rom", "next": "Rom", "reason": "sticky", "stickyUntil": 99},
            {"session": "b", "current": "Rom Ciel", "next": "Rom", "reason": "current_limited", "stickyUntil": null},
            {"session": "c", "current": "Rom", "next": "Rom Ciel", "reason": "sticky_expired"},
            {"session": "d", "current": null, "next": "Rom", "reason": "new_session"},
            {"session": "e", "current": null, "next": null, "reason": "no_account"},
            {"session": "f", "current": "Rom", "next": "Rom", "reason": "something_new"},
            {"current": "Rom"}
        ]});
        let m = parse_route(&body);
        assert_eq!(m.len(), 6);
        let r = |id: &str| m[id].clone();
        assert_eq!(r("a"), RouteInfo { current: Some("Rom".into()), next: Some("Rom".into()), reason: Some("sticky".into()), sticky_until: Some(99) });
        assert_eq!((r("b").next, r("b").reason, r("b").sticky_until), (Some("Rom".into()), Some("current_limited".into()), None));
        assert_eq!(r("c").reason.as_deref(), Some("sticky_expired"));
        assert_eq!((r("d").current, r("d").reason.as_deref()), (None, Some("new_session")));
        assert_eq!((r("e").next, r("e").reason.as_deref()), (None, Some("no_account")));
        assert_eq!(r("f").reason, None);
    }

    #[test]
    fn parse_route_of_an_unexpected_body_is_empty() {
        assert!(parse_route(&json!({"error": "x"})).is_empty());
        assert!(parse_route(&json!(null)).is_empty());
    }
}
