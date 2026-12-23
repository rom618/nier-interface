use crate::AppState;
use crate::db::Pool;
use crate::db::ccflare::{self as cache, CostRow};
use crate::error::{ServiceError, ServiceResult};
use crate::services::stats::{TOPIC_COST_DAYS, Weights, session_weights, topic_sessions};
use crate::services::usage::{JsonApi, Limits, StatsView, TopicCost, UsageSource, UsageView};
use crate::services::warming::GUARD_PERCENT;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use utoipa::ToSchema;

pub const GUARD_FAMILY: &str = "claude";
const IDS_PER_CALL: usize = 100;
pub const ME_TTL_MS: i64 = 45_000;
pub const REFRESH_MS: i64 = 60_000;
const PAST_DAY_REFRESH_MS: i64 = 3_600_000;
pub const PARALLEL_CALLS: usize = 4;

pub struct Ccflare {
    api: Arc<dyn JsonApi>,
    me: tokio::sync::Mutex<Option<(i64, Value, Value)>>,
    gate: Arc<tokio::sync::Semaphore>,
    loading: Arc<std::sync::Mutex<HashSet<(String, String, i64)>>>,
}

fn ccflare_err(e: String) -> ServiceError {
    ServiceError::Internal(format!("ccflare: {e}"))
}

impl Ccflare {
    pub fn new(api: Arc<dyn JsonApi>) -> Self {
        Self { api, me: tokio::sync::Mutex::new(None), gate: Arc::new(tokio::sync::Semaphore::new(PARALLEL_CALLS)), loading: Arc::new(std::sync::Mutex::new(HashSet::new())) }
    }

    async fn me(&self, now_ms: i64) -> Result<(Value, Value), String> {
        let mut cached = self.me.lock().await;
        if let Some((at, bar, usage)) = cached.as_ref()
            && (0..ME_TTL_MS).contains(&(now_ms - at))
        {
            return Ok((bar.clone(), usage.clone()));
        }
        let (bar, usage) = tokio::join!(self.api.get("/api/me/bar"), self.api.get("/api/me/usage"));
        let (bar, usage) = (bar?, usage?);
        *cached = Some((now_ms, bar.clone(), usage.clone()));
        Ok((bar, usage))
    }

    pub async fn conversations(&self, ids: &[String], from: i64, to: i64) -> ServiceResult<HashMap<String, Conversation>> {
        let mut out = HashMap::new();
        for chunk in ids.chunks(IDS_PER_CALL) {
            let body = self.api.get(&list_path(from, to, chunk)).await.map_err(ccflare_err)?;
            out.extend(parse_conversations(&body));
        }
        Ok(out)
    }

    async fn day_costs(&self, pool: &Pool, ids: &[String], spans: &[(i64, i64)], now_ms: i64) -> ServiceResult<HashMap<(String, i64), Conversation>> {
        let from = spans.first().map(|s| s.0).unwrap_or(now_ms);
        let cached: HashMap<(String, i64), CostRow> = cache::load(pool, "day", from).await?.into_iter().map(|r| ((r.conversation.clone(), r.window_start), r)).collect();
        let mut out = HashMap::new();
        let mut calls: Vec<(i64, i64, Vec<String>)> = Vec::new();
        for &(ts, end) in spans {
            let mut missing = Vec::new();
            for id in ids {
                match cached.get(&(id.clone(), ts)) {
                    Some(r) if now_ms - r.fetched_at < if end <= now_ms { PAST_DAY_REFRESH_MS } else { REFRESH_MS } => {
                        out.insert((id.clone(), ts), Conversation { account_pct: r.account_pct, eur: r.eur, models: split_models(&r.models) });
                    }
                    _ => missing.push(id.clone()),
                }
            }
            for chunk in missing.chunks(IDS_PER_CALL) {
                calls.push((ts, end.min(now_ms), chunk.to_vec()));
            }
        }
        let answers = futures_util::future::join_all(calls.iter().map(|(ts, to, chunk)| async move {
            let _slot = self.gate.acquire().await.expect("gate");
            self.api.get(&list_path(*ts, *to, chunk)).await
        }))
        .await;
        let mut rows = Vec::new();
        for ((ts, _, chunk), body) in calls.iter().zip(answers) {
            let found = parse_conversations(&body.map_err(ccflare_err)?);
            for id in chunk {
                let c = found.get(id).cloned().unwrap_or(Conversation { account_pct: 0.0, eur: 0.0, models: Vec::new() });
                rows.push(CostRow { conversation: id.clone(), part: String::new(), window_start: *ts, account_pct: c.account_pct, eur: c.eur, models: c.models.join(","), version: 0.0, fetched_at: now_ms });
                out.insert((id.clone(), *ts), c);
            }
        }
        if !rows.is_empty() {
            cache::save(pool, "day", &rows).await?;
        }
        cache::purge(pool, "day", from).await?;
        Ok(out)
    }

    fn fetch_models(&self, pool: Pool, jobs: Vec<ModelJob>, week_start: i64, now_ms: i64) {
        for job in jobs {
            let key = (job.conversation.clone(), job.model.clone(), week_start);
            if !self.loading.lock().unwrap().insert(key.clone()) {
                continue;
            }
            let (api, gate, loading, pool) = (self.api.clone(), self.gate.clone(), self.loading.clone(), pool.clone());
            tokio::spawn(async move {
                let answer = {
                    let _slot = gate.acquire().await.expect("gate");
                    api.get(&format!("/api/requests/list?conversationId={}&models={}&from={week_start}&to={now_ms}&limit=1", job.conversation, job.model)).await
                };
                match answer {
                    Ok(body) => {
                        let row = CostRow { conversation: job.conversation, part: job.model, window_start: week_start, account_pct: body.pointer("/totals/accountPct").and_then(Value::as_f64).unwrap_or(0.0), eur: body.pointer("/totals/costEur").and_then(Value::as_f64).unwrap_or(0.0), models: String::new(), version: job.version, fetched_at: now_ms };
                        if let Err(e) = cache::save(&pool, "model", &[row]).await {
                            tracing::error!(error = %e, "ccflare model cost write failed");
                        }
                    }
                    Err(e) => tracing::warn!(error = %e, "ccflare model cost read failed"),
                }
                loading.lock().unwrap().remove(&key);
            });
        }
    }
}

fn list_path(from: i64, to: i64, ids: &[String]) -> String {
    format!("/api/conversations/list?from={from}&to={to}&limit=200&ids={}", ids.join(","))
}

fn split_models(s: &str) -> Vec<String> {
    s.split(',').filter(|m| !m.is_empty()).map(str::to_string).collect()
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
pub struct PoolModelCost {
    pub model: String,
    pub account_pct: f64,
    pub eur: f64,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolTopicRow {
    pub family: String,
    pub name: String,
    pub account_pct: f64,
    pub eur: f64,
    pub warm_eur: f64,
    pub conversations: i64,
    pub models: Option<Vec<PoolModelCost>>,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolDayTopic {
    pub family: String,
    pub ts: i64,
    pub name: String,
    pub account_pct: f64,
    pub eur: f64,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct PoolStats {
    pub families: Vec<PoolFamily>,
    pub week_start_ms: i64,
    pub pending: bool,
    pub topics: Vec<PoolTopicRow>,
    pub day_topics: Vec<PoolDayTopic>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conversation {
    pub account_pct: f64,
    pub eur: f64,
    pub models: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelJob {
    pub conversation: String,
    pub model: String,
    pub version: f64,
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
        let models = c.get("models").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        out.insert(id.to_string(), Conversation { account_pct: num(c, "accountPct").unwrap_or(0.0), eur: num(c, "costEur").unwrap_or(0.0), models });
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
        return (PoolStatus::Red, Some(format!("your cap{name} is at {:.1}%", c.used_pct)));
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
    Ok(Limits { refuse: (family.status == PoolStatus::Red).then(|| family.why.unwrap_or_default()), exhausted: family.total > 0 && family.serving == 0 })
}

pub fn model_family(model: &str) -> Option<&'static str> {
    let m = model.to_ascii_lowercase();
    let o_series = m.starts_with('o') && m[1..].starts_with(|c: char| c.is_ascii_digit());
    if m.starts_with("claude") {
        Some("claude")
    } else if m.starts_with("gpt") || m.contains("codex") || o_series {
        Some("codex")
    } else if m.starts_with("gemini") {
        Some("antigravity")
    } else {
        None
    }
}

pub fn model_label(model: &str) -> String {
    let m = model.to_ascii_lowercase();
    ["opus", "sonnet", "haiku"].into_iter().find(|t| m.contains(t)).map(str::to_string).unwrap_or(m)
}

fn label_rank(label: &str) -> usize {
    ["opus", "sonnet", "haiku"].iter().position(|t| *t == label).unwrap_or(3)
}

pub fn day_spans(families: &[PoolFamily]) -> Vec<(i64, i64)> {
    let ts: BTreeSet<i64> = families.iter().flat_map(|f| f.days.iter().map(|d| d.ts)).collect();
    let ts: Vec<i64> = ts.into_iter().collect();
    ts.iter().enumerate().map(|(i, t)| (*t, ts.get(i + 1).copied().unwrap_or(t + DAY_MS))).collect()
}

pub struct StatsInput<'a> {
    pub families: Vec<PoolFamily>,
    pub week_start_ms: i64,
    pub spans: &'a [(i64, i64)],
    pub by_topic: &'a [(i64, String)],
    pub topic_names: &'a HashMap<i64, String>,
    pub days: &'a HashMap<(String, i64), Conversation>,
    pub model_rows: &'a HashMap<(String, String), CostRow>,
    pub weights: &'a HashMap<String, Weights>,
    pub now_ms: i64,
}

struct Week {
    pct: f64,
    eur: f64,
    models: BTreeSet<String>,
    all_models: BTreeSet<String>,
}

fn week_of(session: &str, input: &StatsInput) -> Week {
    let mut w = Week { pct: 0.0, eur: 0.0, models: BTreeSet::new(), all_models: BTreeSet::new() };
    for (ts, _) in input.spans {
        let Some(d) = input.days.get(&(session.to_string(), *ts)) else { continue };
        w.all_models.extend(d.models.iter().cloned());
        if *ts >= input.week_start_ms {
            w.pct += d.account_pct;
            w.eur += d.eur;
            w.models.extend(d.models.iter().cloned());
        }
    }
    w
}

fn model_split(session: &str, w: &Week, input: &StatsInput, jobs: &mut Vec<ModelJob>) -> Option<Vec<(String, f64, f64)>> {
    if w.models.len() <= 1 {
        return Some(w.models.iter().map(|m| (m.clone(), w.pct, w.eur)).collect());
    }
    let mut entries = Vec::new();
    for m in &w.models {
        let e = input.model_rows.get(&(session.to_string(), m.clone()));
        if !e.is_some_and(|e| e.version == w.eur || input.now_ms - e.fetched_at < REFRESH_MS) {
            jobs.push(ModelJob { conversation: session.to_string(), model: m.clone(), version: w.eur });
        }
        entries.push(e.map(|e| (m.clone(), e.account_pct, e.eur)));
    }
    let entries: Vec<(String, f64, f64)> = entries.into_iter().collect::<Option<_>>()?;
    let (sp, se) = entries.iter().fold((0.0, 0.0), |(p, e), x| (p + x.1, e + x.2));
    Some(entries.into_iter().map(|(m, p, e)| (m, if sp > 0.0 { w.pct * p / sp } else { 0.0 }, if se > 0.0 { w.eur * e / se } else { 0.0 })).collect())
}

fn family_shares(w: &Week, split: Option<&Vec<(String, f64, f64)>>) -> Vec<(String, f64, f64)> {
    if let Some(split) = split.filter(|s| s.len() > 1) {
        let (sp, se) = split.iter().fold((0.0, 0.0), |(p, e), x| (p + x.1, e + x.2));
        let mut by: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
        for (m, p, e) in split {
            if let Some(f) = model_family(m) {
                let x = by.entry(f).or_default();
                x.0 += p;
                x.1 += e;
            }
        }
        if sp > 0.0 || se > 0.0 {
            return by.into_iter().map(|(f, (p, e))| (f.to_string(), if sp > 0.0 { p / sp } else { 0.0 }, if se > 0.0 { e / se } else { 0.0 })).collect();
        }
    }
    let models = if w.models.is_empty() { &w.all_models } else { &w.models };
    models.iter().find_map(|m| model_family(m)).map(|f| vec![(f.to_string(), 1.0, 1.0)]).unwrap_or_default()
}

pub fn build_stats(input: StatsInput) -> (PoolStats, Vec<ModelJob>) {
    let mut jobs = Vec::new();
    let mut pending = false;
    let mut rows: BTreeMap<(String, String), (PoolTopicRow, bool)> = BTreeMap::new();
    let mut models: HashMap<(String, String), BTreeMap<String, (f64, f64)>> = HashMap::new();
    let mut day_rows: BTreeMap<(String, i64, String), (f64, f64)> = BTreeMap::new();
    let mut counted: HashSet<&String> = HashSet::new();
    for (topic_id, session) in input.by_topic {
        let Some(name) = input.topic_names.get(topic_id) else { continue };
        if !counted.insert(session) {
            continue;
        }
        let w = week_of(session, &input);
        let split = model_split(session, &w, &input, &mut jobs);
        pending |= split.is_none();
        let shares = family_shares(&w, split.as_ref());
        for (family, sp, se) in &shares {
            for (ts, _) in input.spans {
                if let Some(d) = input.days.get(&(session.clone(), *ts)).filter(|d| d.account_pct > 0.0 || d.eur > 0.0) {
                    let x = day_rows.entry((family.clone(), *ts, name.clone())).or_default();
                    x.0 += d.account_pct * sp;
                    x.1 += d.eur * se;
                }
            }
            if w.pct <= 0.0 && w.eur <= 0.0 {
                continue;
            }
            let key = (family.clone(), name.clone());
            let (row, known) = rows.entry(key.clone()).or_insert_with(|| (PoolTopicRow { family: family.clone(), name: name.clone(), account_pct: 0.0, eur: 0.0, warm_eur: 0.0, conversations: 0, models: None }, true));
            let eur = w.eur * se;
            row.account_pct += w.pct * sp;
            row.eur += eur;
            row.conversations += 1;
            if let Some(wt) = input.weights.get(session)
                && wt.real + wt.warm > 0.0
            {
                row.warm_eur += eur * wt.warm / (wt.real + wt.warm);
            }
            match &split {
                Some(split) => {
                    let m = models.entry(key).or_default();
                    for (model, p, e) in split.iter().filter(|(m, _, _)| model_family(m) == Some(family.as_str())) {
                        let x = m.entry(model_label(model)).or_default();
                        x.0 += p;
                        x.1 += e;
                    }
                }
                None => *known = false,
            }
        }
    }
    let mut topics: Vec<PoolTopicRow> = rows
        .into_iter()
        .map(|(key, (mut row, known))| {
            if known {
                let mut list: Vec<PoolModelCost> = models.remove(&key).unwrap_or_default().into_iter().map(|(model, (account_pct, eur))| PoolModelCost { model, account_pct, eur }).collect();
                list.sort_by_key(|m| (label_rank(&m.model), m.model.clone()));
                row.models = Some(list);
            }
            row
        })
        .collect();
    topics.sort_by(|x, y| x.family.cmp(&y.family).then(y.eur.partial_cmp(&x.eur).unwrap_or(std::cmp::Ordering::Equal)));
    let day_topics = day_rows.into_iter().map(|((family, ts, name), (account_pct, eur))| PoolDayTopic { family, ts, name, account_pct, eur }).collect();
    (PoolStats { families: input.families, week_start_ms: input.week_start_ms, pending, topics, day_topics }, jobs)
}

#[async_trait]
impl UsageSource for Ccflare {
    fn name(&self) -> &'static str {
        "ccflare"
    }

    async fn usage(&self, _: &AppState, now_ms: i64) -> ServiceResult<UsageView> {
        let (bar, usage) = self.me(now_ms).await.map_err(ccflare_err)?;
        Ok(UsageView::Pool { families: families(&bar, &usage) })
    }

    async fn stats(&self, state: &AppState, now_ms: i64) -> ServiceResult<StatsView> {
        let (bar, usage) = self.me(now_ms).await.map_err(ccflare_err)?;
        let families = families(&bar, &usage);
        let week_start_ms = families.iter().filter_map(|f| week_start_ms(&f.days)).min().unwrap_or(now_ms - 7 * DAY_MS);
        let spans = day_spans(&families);
        let from = spans.first().map_or(week_start_ms, |s| s.0.min(week_start_ms));
        let topic_names: HashMap<i64, String> = crate::db::topics::list_topics(&state.pool).await?.into_iter().map(|t| (t.id, t.name)).collect();
        let by_topic = crate::db::warmups::sessions_by_topic(&state.pool, from).await?;
        let mut ids: Vec<String> = by_topic.iter().map(|(_, s)| s.clone()).collect();
        ids.sort();
        ids.dedup();
        let days = self.day_costs(&state.pool, &ids, &spans, now_ms).await?;
        let model_rows: HashMap<(String, String), CostRow> = cache::load(&state.pool, "model", week_start_ms).await?.into_iter().filter(|r| r.window_start == week_start_ms).map(|r| ((r.conversation.clone(), r.part.clone()), r)).collect();
        cache::purge(&state.pool, "model", week_start_ms).await?;
        let weights = session_weights(state).await?;
        let (pool, jobs) = build_stats(StatsInput { families, week_start_ms, spans: &spans, by_topic: &by_topic, topic_names: &topic_names, days: &days, model_rows: &model_rows, weights: &weights, now_ms });
        self.fetch_models(state.pool.clone(), jobs, week_start_ms, now_ms);
        Ok(StatsView::Pool { pool })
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

    async fn limits(&self, now_ms: i64) -> Result<Limits, String> {
        let (bar, usage) = self.me(now_ms).await?;
        guard_limits(&bar, &usage)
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
        assert_eq!(guard_limits(&bar(ok.clone(), json!(null)), &usage(1, json!([]), holds())), Ok(Limits { refuse: None, exhausted: false }));
        assert!(guard_limits(&bar(ok.clone(), json!(null)), &usage(0, json!([]), holds())).unwrap().exhausted);
        let refused = guard_limits(&bar(ok.clone(), json!({"name": "daily", "usedPct": 91})), &usage(1, json!([]), holds())).unwrap();
        assert_eq!(refused.refuse.as_deref(), Some("your cap daily is at 91.0%"));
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
        assert_eq!(m["s1"], Conversation { account_pct: 3.5, eur: 1.25, models: Vec::new() });
        assert_eq!(m["s2"].account_pct, 0.0);
        assert!(parse_conversations(&json!({"error": "x"})).is_empty());
    }

    const D0: i64 = 1_796_169_600_000;

    fn fam(name: &str) -> PoolFamily {
        PoolFamily { name: name.into(), today_pct: 0.0, today_eur: 0.0, week_pct: 0.0, week_eur: 0.0, days: (0..7).map(|i| PoolDay { ts: D0 + i * DAY_MS, account_pct: 0.0, eur: 0.0 }).collect(), serving: 1, total: 1, on_credits: 0, banked: 0, caps: vec![], forecast: None, status: PoolStatus::Green, why: None }
    }

    fn conv(pct: f64, eur: f64, models: &[&str]) -> Conversation {
        Conversation { account_pct: pct, eur, models: models.iter().map(|m| m.to_string()).collect() }
    }

    fn cost(session: &str, model: &str, pct: f64, eur: f64, version: f64, fetched_at: i64) -> ((String, String), CostRow) {
        ((session.into(), model.into()), CostRow { conversation: session.into(), part: model.into(), window_start: D0 + 5 * DAY_MS, account_pct: pct, eur, models: String::new(), version, fetched_at })
    }

    fn run(models: &HashMap<(String, String), CostRow>, now_ms: i64) -> (PoolStats, Vec<ModelJob>) {
        let families = vec![fam("claude"), fam("codex")];
        let spans = day_spans(&families);
        let by_topic: Vec<(i64, String)> = [(1, "s1"), (1, "s2"), (2, "s3"), (2, "s4"), (2, "s1")].into_iter().map(|(t, s)| (t, s.to_string())).collect();
        let names: HashMap<i64, String> = [(1, "job".to_string()), (2, "web".to_string())].into();
        let days: HashMap<(String, i64), Conversation> = [
            (("s1", 4), conv(1.0, 0.5, &["claude-opus-5-5"])),
            (("s1", 5), conv(2.0, 1.0, &["claude-haiku-5-5", "claude-opus-5-5"])),
            (("s1", 6), conv(3.0, 1.5, &["claude-opus-5-5"])),
            (("s2", 6), conv(4.0, 2.0, &["gpt-6.2-sol"])),
            (("s3", 6), conv(1.0, 0.4, &["claude-sonnet-5-5"])),
            (("s4", 6), conv(4.0, 2.0, &["claude-opus-5-5", "gpt-6.2-sol"])),
        ]
        .into_iter()
        .map(|((s, d), c)| ((s.to_string(), D0 + d * DAY_MS), c))
        .collect();
        build_stats(StatsInput { families, week_start_ms: D0 + 5 * DAY_MS, spans: &spans, by_topic: &by_topic, topic_names: &names, days: &days, model_rows: models, weights: &HashMap::new(), now_ms })
    }

    type Row = (String, f64, f64, Option<Vec<(String, f64, f64)>>);

    fn rows(p: &PoolStats, family: &str) -> Vec<Row> {
        p.topics.iter().filter(|t| t.family == family).map(|t| (t.name.clone(), t.account_pct, t.eur, t.models.as_ref().map(|m| m.iter().map(|m| (m.model.clone(), m.account_pct, m.eur)).collect()))).collect()
    }

    #[test]
    fn topics_split_by_family_count_since_monday_and_wait_for_the_model_split() {
        let now = D0 + 7 * DAY_MS;
        let (p, jobs) = run(&HashMap::new(), now);
        assert!(p.pending);
        let job = |s: &str, m: &str, v: f64| ModelJob { conversation: s.into(), model: m.into(), version: v };
        assert_eq!(jobs, vec![job("s1", "claude-haiku-5-5", 2.5), job("s1", "claude-opus-5-5", 2.5), job("s4", "claude-opus-5-5", 2.0), job("s4", "gpt-6.2-sol", 2.0)]);
        assert_eq!(rows(&p, "claude"), vec![("job".into(), 5.0, 2.5, None), ("web".into(), 5.0, 2.4, None)], "s1's day before Monday is left out; s4 waits on the claude side");
        assert_eq!(rows(&p, "codex"), vec![("job".into(), 4.0, 2.0, Some(vec![("gpt-6.2-sol".into(), 4.0, 2.0)]))]);
        let day = |f: &str, d: i64, n: &str| p.day_topics.iter().find(|x| x.family == f && x.ts == D0 + d * DAY_MS && x.name == n).map(|x| (x.account_pct, x.eur));
        assert_eq!(day("claude", 4, "job"), Some((1.0, 0.5)), "the day table reaches before Monday");
        assert_eq!(day("claude", 6, "web"), Some((5.0, 2.4)));
        assert_eq!(day("codex", 6, "job"), Some((4.0, 2.0)));
        assert_eq!(p.day_topics.iter().filter(|x| x.family == "codex").count(), 1);

        let cached: HashMap<(String, String), CostRow> = [cost("s1", "claude-opus-5-5", 4.0, 2.0, 2.5, 0), cost("s1", "claude-haiku-5-5", 1.0, 0.5, 2.5, 0), cost("s4", "claude-opus-5-5", 3.0, 1.0, 2.0, 0), cost("s4", "gpt-6.2-sol", 1.0, 1.0, 2.0, 0)].into();
        let (p, jobs) = run(&cached, now);
        assert!(!p.pending && jobs.is_empty(), "{jobs:?}");
        assert_eq!(rows(&p, "claude"), vec![("job".into(), 5.0, 2.5, Some(vec![("opus".into(), 4.0, 2.0), ("haiku".into(), 1.0, 0.5)])), ("web".into(), 4.0, 1.4, Some(vec![("opus".into(), 3.0, 1.0), ("sonnet".into(), 1.0, 0.4)]))]);
        assert_eq!(rows(&p, "codex"), vec![("job".into(), 4.0, 2.0, Some(vec![("gpt-6.2-sol".into(), 4.0, 2.0)])), ("web".into(), 1.0, 1.0, Some(vec![("gpt-6.2-sol".into(), 1.0, 1.0)]))], "a conversation mixing families is split by its models");
    }

    #[test]
    fn a_split_read_for_an_older_total_is_used_scaled_and_asked_again_at_most_once_a_minute() {
        let now = D0 + 7 * DAY_MS;
        let stale: HashMap<(String, String), CostRow> = [cost("s1", "claude-opus-5-5", 3.0, 1.0, 2.0, now - 2 * REFRESH_MS), cost("s1", "claude-haiku-5-5", 1.0, 1.0, 2.0, now - 2 * REFRESH_MS), cost("s4", "claude-opus-5-5", 3.0, 1.0, 2.0, 0), cost("s4", "gpt-6.2-sol", 1.0, 1.0, 2.0, 0)].into();
        let (p, jobs) = run(&stale, now);
        assert!(!p.pending);
        assert_eq!(jobs.iter().map(|j| (j.conversation.as_str(), j.version)).collect::<Vec<_>>(), [("s1", 2.5), ("s1", 2.5)]);
        assert_eq!(rows(&p, "claude")[0].3, Some(vec![("opus".into(), 3.75, 1.25), ("haiku".into(), 1.25, 1.25)]));
        let recent: HashMap<(String, String), CostRow> = stale.into_iter().map(|(k, mut r)| {
                r.fetched_at = now - REFRESH_MS + 1;
                (k, r)
            })
            .collect();
        assert!(run(&recent, now).1.is_empty(), "read under a minute ago");
    }

    #[test]
    fn models_map_to_their_engine_family_and_claude_tiers() {
        assert_eq!([model_family("claude-opus-5-5"), model_family("gpt-6.2-sol"), model_family("o4-mini"), model_family("gpt-5-codex"), model_family("gemini-3-pro"), model_family("(unknown)"), model_family("opus-ish")], [Some("claude"), Some("codex"), Some("codex"), Some("codex"), Some("antigravity"), None, None]);
        assert_eq!([model_label("claude-opus-5-5"), model_label("claude-sonnet-5"), model_label("claude-haiku-5-5"), model_label("gpt-6.2-sol")], ["opus", "sonnet", "haiku", "gpt-6.2-sol"]);
        let spans = day_spans(&[fam("claude")]);
        assert_eq!((spans.len(), spans[0], spans[6]), (7, (D0, D0 + DAY_MS), (D0 + 6 * DAY_MS, D0 + 7 * DAY_MS)));
    }
}
