use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::stats::{TOPIC_COST_DAYS, session_weights, topic_sessions};
use crate::services::usage::{JsonApi, Limits, StatsView, TopicCost, UsageSource, UsageView};
use crate::services::warming::GUARD_PERCENT;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use utoipa::ToSchema;

pub const GUARD_FAMILY: &str = "claude";
const IDS_PER_CALL: usize = 100;

pub struct Ccflare {
    api: Arc<dyn JsonApi>,
}

impl Ccflare {
    pub fn new(api: Arc<dyn JsonApi>) -> Self {
        Self { api }
    }

    async fn me(&self) -> ServiceResult<(Value, Value)> {
        let (bar, usage) = tokio::join!(self.api.get("/api/me/bar"), self.api.get("/api/me/usage"));
        let err = |e: String| ServiceError::Internal(format!("ccflare: {e}"));
        Ok((bar.map_err(err)?, usage.map_err(err)?))
    }

    pub async fn conversations(&self, ids: &[String], from: i64, to: i64) -> ServiceResult<HashMap<String, Conversation>> {
        let mut out = HashMap::new();
        for chunk in ids.chunks(IDS_PER_CALL) {
            let body = self.api.get(&format!("/api/conversations/list?from={from}&to={to}&limit=200&ids={}", chunk.join(","))).await.map_err(|e| ServiceError::Internal(format!("ccflare: {e}")))?;
            out.extend(parse_conversations(&body));
        }
        Ok(out)
    }
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolCap {
    pub name: String,
    pub used_pct: f64,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolForecast {
    pub left_accounts: f64,
    pub dry_at: Option<i64>,
    pub shortfall_pct: Option<f64>,
    pub holds_with_banked: bool,
    pub next_week_needed: Option<f64>,
    pub next_week_have: Option<f64>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolDay {
    pub ts: i64,
    pub account_pct: f64,
    pub eur: f64,
}

#[derive(Clone, Copy, Debug, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PoolStatus {
    Green,
    Amber,
    Red,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolFamily {
    pub name: String,
    pub today_pct: f64,
    pub today_eur: f64,
    pub week_pct: f64,
    pub week_eur: f64,
    pub days: Vec<PoolDay>,
    pub serving: i64,
    pub total: i64,
    pub on_credits: i64,
    pub banked: i64,
    pub caps: Vec<PoolCap>,
    pub forecast: Option<PoolForecast>,
    pub status: PoolStatus,
    pub why: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolTopicRow {
    pub name: String,
    pub account_pct: f64,
    pub eur: f64,
    pub warm_eur: f64,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolStats {
    pub families: Vec<PoolFamily>,
    pub week_start_ms: i64,
    pub week_eur: f64,
    pub outside_eur: f64,
    pub conversations: i64,
    pub topics: Vec<PoolTopicRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conversation {
    pub account_pct: f64,
    pub eur: f64,
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn time_ms(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    v.as_i64().or_else(|| v.as_str().and_then(crate::engine::claude_code::transcript::parse_timestamp_ms))
}

pub fn parse_conversations(body: &Value) -> HashMap<String, Conversation> {
    let mut out = HashMap::new();
    for c in body.get("items").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = c.get("id").and_then(Value::as_str) else { continue };
        out.insert(id.to_string(), Conversation { account_pct: num(c, "accountPct").unwrap_or(0.0), eur: num(c, "costEur").unwrap_or(0.0) });
    }
    out
}

fn parse_cap(c: &Value) -> Option<PoolCap> {
    Some(PoolCap { name: c.get("name").and_then(Value::as_str).unwrap_or("").to_string(), used_pct: num(c, "usedPct")?, resets_at: time_ms(c.get("resetsAt")) })
}

fn parse_forecast(f: &Value) -> Option<PoolForecast> {
    let next = f.get("nextWeek");
    Some(PoolForecast {
        left_accounts: num(f, "leftAccounts")?,
        dry_at: time_ms(f.get("dryAt")),
        shortfall_pct: num(f, "shortfallPct"),
        holds_with_banked: f.get("holdsWithBanked").and_then(Value::as_bool).unwrap_or(false),
        next_week_needed: next.and_then(|n| num(n, "needed")),
        next_week_have: next.and_then(|n| num(n, "have")),
    })
}

pub fn pool_status(live: i64, caps: &[PoolCap], bar_family: Option<&Value>, forecast: Option<&PoolForecast>) -> (PoolStatus, Option<String>) {
    if live == 0 {
        return (PoolStatus::Red, Some("no account of the pool is serving".into()));
    }
    let bar_cap = bar_family.and_then(|b| b.get("cap")).and_then(parse_cap);
    if let Some(c) = caps.iter().chain(bar_cap.as_ref()).find(|c| c.used_pct >= GUARD_PERCENT) {
        let name = if c.name.is_empty() { String::new() } else { format!(" {}", c.name) };
        return (PoolStatus::Red, Some(format!("your cap{name} is at {}%", c.used_pct.round())));
    }
    let serving: Vec<&Value> = bar_family.and_then(|b| b.get("accounts")).and_then(Value::as_array).into_iter().flatten().filter(|a| a.get("serving").and_then(Value::as_bool) == Some(true)).collect();
    let spent = |a: &&Value| a.get("onCredits").and_then(Value::as_bool) != Some(true) && (num(a, "used5h").unwrap_or(0.0) >= GUARD_PERCENT || num(a, "used7d").unwrap_or(0.0) >= GUARD_PERCENT);
    if !serving.is_empty() && serving.iter().all(spent) {
        return (PoolStatus::Red, Some("every serving account is at 90% of its 5-hour or 7-day limit".into()));
    }
    match forecast {
        Some(f) if f.dry_at.is_some() => (PoolStatus::Amber, Some("the pool runs dry before the weekly reset".into())),
        Some(f) if f.shortfall_pct.is_some_and(|s| s > 0.0) => (PoolStatus::Amber, Some("the pool is short of accounts for this week".into())),
        _ => (PoolStatus::Green, None),
    }
}

const DAY_MS: i64 = 86_400_000;

fn local_offset_ms(midnight_ts: i64) -> i64 {
    let r = (-midnight_ts).rem_euclid(DAY_MS);
    if r > DAY_MS / 2 { r - DAY_MS } else { r }
}

pub fn week_start_ms(days: &[PoolDay]) -> Option<i64> {
    days.iter().rev().find(|d| (d.ts + local_offset_ms(d.ts)).div_euclid(DAY_MS).rem_euclid(7) == 4).map(|d| d.ts)
}

pub fn families(bar: &Value, usage: &Value) -> Vec<PoolFamily> {
    let mut out = Vec::new();
    for (name, u) in usage.get("families").and_then(Value::as_object).into_iter().flatten() {
        let b = bar.pointer(&format!("/families/{name}"));
        let days: Vec<PoolDay> = u.get("days").and_then(Value::as_array).into_iter().flatten().filter_map(|d| Some(PoolDay { ts: d.get("ts")?.as_i64()?, account_pct: num(d, "accountPct").unwrap_or(0.0), eur: num(d, "costEur").unwrap_or(0.0) })).collect();
        let caps: Vec<PoolCap> = u.get("caps").and_then(Value::as_array).into_iter().flatten().filter_map(parse_cap).collect();
        let forecast = u.get("forecast").and_then(parse_forecast);
        let pool = |k: &str| u.pointer(&format!("/pool/{k}")).and_then(Value::as_i64).unwrap_or(0);
        let since = week_start_ms(&days).unwrap_or(i64::MAX);
        let (status, why) = pool_status(pool("live"), &caps, b, forecast.as_ref());
        out.push(PoolFamily {
            name: name.clone(),
            today_pct: b.and_then(|b| num(b, "todayPct")).or_else(|| days.last().map(|d| d.account_pct)).unwrap_or(0.0),
            today_eur: days.last().map(|d| d.eur).unwrap_or(0.0),
            week_pct: days.iter().filter(|d| d.ts >= since).map(|d| d.account_pct).sum(),
            week_eur: days.iter().filter(|d| d.ts >= since).map(|d| d.eur).sum(),
            days,
            serving: pool("live"),
            total: pool("total"),
            on_credits: pool("onCredits"),
            banked: pool("banked"),
            caps,
            forecast,
            status,
            why,
        });
    }
    out
}

pub fn guard_limits(bar: &Value, usage: &Value) -> Result<Limits, String> {
    if bar.pointer(&format!("/families/{GUARD_FAMILY}/accounts")).and_then(Value::as_array).is_none() {
        return Err(format!("no {GUARD_FAMILY} accounts in /api/me/bar"));
    }
    let family = families(bar, usage).into_iter().find(|f| f.name == GUARD_FAMILY).ok_or_else(|| format!("no {GUARD_FAMILY} family in /api/me/usage"))?;
    Ok(Limits { refuse: (family.status == PoolStatus::Red).then(|| family.why.unwrap_or_default()) })
}

#[async_trait]
impl UsageSource for Ccflare {
    fn name(&self) -> &'static str {
        "ccflare"
    }

    async fn usage(&self, _: &AppState, _: i64) -> ServiceResult<UsageView> {
        let (bar, usage) = self.me().await?;
        Ok(UsageView::Pool { families: families(&bar, &usage) })
    }

    async fn stats(&self, state: &AppState, now_ms: i64) -> ServiceResult<StatsView> {
        let (bar, usage) = self.me().await?;
        let families = families(&bar, &usage);
        let week_start_ms = families.iter().filter_map(|f| week_start_ms(&f.days)).min().unwrap_or(now_ms - 7 * DAY_MS);
        let topic_names: HashMap<i64, String> = crate::db::topics::list_topics(&state.pool).await?.into_iter().map(|t| (t.id, t.name)).collect();
        let by_topic = crate::db::warmups::sessions_by_topic(&state.pool, week_start_ms).await?;
        let mut ids: Vec<String> = by_topic.iter().map(|(_, s)| s.clone()).collect();
        ids.sort();
        ids.dedup();
        let found = self.conversations(&ids, week_start_ms, now_ms).await?;
        let weights = session_weights(state).await?;
        let mut rows: HashMap<String, PoolTopicRow> = HashMap::new();
        let mut counted: std::collections::HashSet<&String> = std::collections::HashSet::new();
        for (topic_id, session) in &by_topic {
            let (Some(c), Some(name)) = (found.get(session), topic_names.get(topic_id)) else { continue };
            if !counted.insert(session) {
                continue;
            }
            let row = rows.entry(name.clone()).or_insert(PoolTopicRow { name: name.clone(), account_pct: 0.0, eur: 0.0, warm_eur: 0.0 });
            row.account_pct += c.account_pct;
            row.eur += c.eur;
            if let Some(w) = weights.get(session)
                && w.real + w.warm > 0.0
            {
                row.warm_eur += c.eur * w.warm / (w.real + w.warm);
            }
        }
        let mut topics: Vec<PoolTopicRow> = rows.into_values().collect();
        topics.sort_by(|x, y| y.eur.partial_cmp(&x.eur).unwrap_or(std::cmp::Ordering::Equal));
        let week_eur: f64 = families.iter().map(|f| f.week_eur).sum();
        let nier_eur: f64 = topics.iter().map(|t| t.eur).sum();
        Ok(StatsView::Pool { pool: PoolStats { families, week_start_ms, week_eur, outside_eur: (week_eur - nier_eur).max(0.0), conversations: counted.len() as i64, topics } })
    }

    async fn thread_accounts(&self, _: &AppState, _: i64) -> ServiceResult<Vec<crate::services::stats::ThreadAccount>> {
        Ok(Vec::new())
    }

    async fn topic_cost(&self, state: &AppState, topic_id: i64, now_ms: i64) -> ServiceResult<TopicCost> {
        let from = now_ms - TOPIC_COST_DAYS * 86_400_000;
        let ids = topic_sessions(state, topic_id, from).await?;
        let found = self.conversations(&ids, from, now_ms).await?;
        Ok(TopicCost::Share { account_pct: found.values().map(|c| c.account_pct).sum(), eur: found.values().map(|c| c.eur).sum() })
    }

    async fn limits(&self, _: i64) -> Result<Limits, String> {
        let (bar, usage) = tokio::join!(self.api.get("/api/me/bar"), self.api.get("/api/me/usage"));
        guard_limits(&bar?, &usage?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bar(accounts: Value, cap: Value) -> Value {
        json!({"families": {"claude": {"todayPct": 7.7, "cap": cap, "accounts": accounts}}})
    }

    fn usage(live: i64, caps: Value, forecast: Value) -> Value {
        json!({"families": {"claude": {
            "days": [{"ts": 1_796_169_600_000_i64, "accountPct": 4.0, "costEur": 1.5}, {"ts": 1_796_256_000_000_i64, "accountPct": 0, "costEur": 0}, {"ts": 1_796_342_400_000_i64, "accountPct": 3.0, "costEur": 1.0}, {"ts": 1_796_428_800_000_i64, "accountPct": 5.0, "costEur": 2.0}, {"ts": 1_796_601_600_000_i64, "accountPct": 0, "costEur": 0}, {"ts": 1_796_601_600_000_i64, "accountPct": 13.1, "costEur": 3.0}, {"ts": 1_796_688_000_000_i64, "accountPct": 14.8, "costEur": 4.0}],
            "pool": {"live": live, "total": 6, "banked": 6, "onCredits": 0},
            "forecast": forecast,
            "caps": caps
        }}})
    }

    fn acct(u5: Value, u7: Value, serving: bool) -> Value {
        json!({"used5h": u5, "used7d": u7, "serving": serving, "onCredits": false, "creditsPct": null, "blocking": [], "size": 1})
    }

    fn holds() -> Value {
        json!({"leftAccounts": 3.9, "dryAt": null, "shortfallPct": 0, "holdsWithBanked": false, "nextWeek": {"needed": 7.6, "have": 5.5}})
    }

    #[test]
    fn a_family_sums_its_week_since_monday_and_reads_today_from_the_bar() {
        let f = &families(&bar(json!([acct(json!(null), json!(98), true), acct(json!(null), json!(14), true)]), json!(null)), &usage(5, json!([]), holds()))[0];
        assert_eq!((f.name.as_str(), f.today_pct, f.today_eur, f.week_pct, f.week_eur), ("claude", 7.7, 4.0, 27.9, 7.0));
        assert_eq!((f.serving, f.total, f.banked, f.on_credits), (5, 6, 6, 0));
        assert_eq!(f.forecast.as_ref().map(|x| (x.left_accounts, x.dry_at, x.next_week_needed)), Some((3.9, None, Some(7.6))));
        assert_eq!((f.status, f.why.clone()), (PoolStatus::Green, None));
        assert_eq!(f.days.len(), 7);
        assert_eq!(week_start_ms(&f.days), Some(1_796_601_600_000));
    }

    #[test]
    fn the_week_starts_on_the_monday_midnight_of_ccflares_days_in_any_timezone() {
        let day = |ts: i64| PoolDay { ts, account_pct: 0.0, eur: 0.0 };
        let cet = 3_600_000;
        let days: Vec<PoolDay> = (0..7).map(|i| day(1_796_169_600_000 + i * DAY_MS - cet)).collect();
        assert_eq!(week_start_ms(&days), Some(1_796_601_600_000 - cet));
        let west: Vec<PoolDay> = (0..7).map(|i| day(1_796_169_600_000 + i * DAY_MS + 5 * cet)).collect();
        assert_eq!(week_start_ms(&west), Some(1_796_601_600_000 + 5 * cet));
        assert_eq!(week_start_ms(&days[..2]), None);
    }

    #[test]
    fn the_pool_dot_is_red_amber_or_green_by_the_documented_rule() {
        let ok = json!([acct(json!(null), json!(98), true), acct(json!(10), json!(14), true), acct(json!(100), json!(14), false)]);
        let status = |b: Value, u: Value| families(&b, &u)[0].status;
        assert_eq!(status(bar(ok.clone(), json!(null)), usage(5, json!([]), holds())), PoolStatus::Green);
        assert_eq!(status(bar(ok.clone(), json!(null)), usage(0, json!([]), holds())), PoolStatus::Red, "nobody serving");
        assert_eq!(status(bar(ok.clone(), json!(null)), usage(5, json!([{"name": "weekly", "usedPct": 90, "resetsAt": 5}]), holds())), PoolStatus::Red, "a cap at 90%");
        assert_eq!(status(bar(ok.clone(), json!({"usedPct": 95})), usage(5, json!([]), holds())), PoolStatus::Red, "the bar's cap at 95%");
        assert_eq!(status(bar(ok.clone(), json!(null)), usage(5, json!([{"name": "weekly", "usedPct": 89.9}]), holds())), PoolStatus::Green);
        let spent = json!([acct(json!(null), json!(90), true), acct(json!(95), json!(10), true), acct(json!(0), json!(0), false)]);
        assert_eq!(status(bar(spent, json!(null)), usage(5, json!([]), holds())), PoolStatus::Red, "every serving account at 90%");
        let credits = json!([acct(json!(null), json!(100), true), {"used5h": null, "used7d": 100, "serving": true, "onCredits": true}]);
        assert_eq!(status(bar(credits, json!(null)), usage(5, json!([]), holds())), PoolStatus::Green, "an account serving on credits has room");
        let dry = json!({"leftAccounts": 0, "dryAt": 1_796_644_800_000_i64, "shortfallPct": 73.7, "holdsWithBanked": false, "nextWeek": null});
        assert_eq!(status(bar(ok.clone(), json!(null)), usage(5, json!([]), dry)), PoolStatus::Amber);
        let short = json!({"leftAccounts": 1, "dryAt": null, "shortfallPct": 2.0, "holdsWithBanked": true, "nextWeek": null});
        assert_eq!(status(bar(ok.clone(), json!(null)), usage(5, json!([]), short)), PoolStatus::Amber);
        assert_eq!(status(bar(ok, json!(null)), usage(5, json!([]), json!(null))), PoolStatus::Green, "no forecast");
    }

    #[test]
    fn the_guard_refuses_on_red_and_on_missing_claude_data() {
        let ok = json!([acct(json!(null), json!(40), true)]);
        assert_eq!(guard_limits(&bar(ok.clone(), json!(null)), &usage(1, json!([]), holds())), Ok(Limits { refuse: None }));
        let refused = guard_limits(&bar(ok.clone(), json!({"name": "daily", "usedPct": 91})), &usage(1, json!([]), holds())).unwrap();
        assert_eq!(refused.refuse.as_deref(), Some("your cap daily is at 91%"));
        let spent = json!([acct(json!(92), json!(40), true), acct(json!(null), json!(40), false)]);
        assert!(guard_limits(&bar(spent, json!(null)), &usage(1, json!([]), holds())).unwrap().refuse.is_some());
        let dry = json!({"leftAccounts": 0, "dryAt": 5, "shortfallPct": 10, "holdsWithBanked": false, "nextWeek": null});
        assert_eq!(guard_limits(&bar(ok.clone(), json!(null)), &usage(1, json!([]), dry)).unwrap().refuse, None, "amber still warms");
        assert!(guard_limits(&json!({"families": {"codex": {"accounts": []}}}), &usage(1, json!([]), holds())).is_err());
        assert!(guard_limits(&bar(ok, json!(null)), &json!({"families": {}})).is_err());
    }

    #[test]
    fn conversations_are_keyed_by_session_id() {
        let body = json!({"items": [{"id": "s1", "accountPct": 3.5, "costEur": 1.25, "turns": 4}, {"id": "s2", "accountPct": null, "costEur": 0.5}, {"turns": 1}], "nextCursor": null, "total": 3});
        let m = parse_conversations(&body);
        assert_eq!(m.len(), 2);
        assert_eq!(m["s1"], Conversation { account_pct: 3.5, eur: 1.25 });
        assert_eq!(m["s2"].account_pct, 0.0);
        assert!(parse_conversations(&json!({"error": "x"})).is_empty());
    }
}
