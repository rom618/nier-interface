use crate::AppState;
use crate::db::app_logs::{self as q, Row};
use crate::error::ServiceResult;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

pub const TARGET: &str = "applog";
pub const QUEUE: usize = 4096;
pub const ID_KEYS: &[&str] = &["topic", "thread", "worker", "session", "item", "pending", "run", "proposal", "transcript", "event", "bug", "key"];
pub const BATCH_LINES: usize = 500;
pub const BATCH_BYTES: usize = 250_000;
pub const SHIP_EVERY: Duration = Duration::from_secs(5);
pub const REDACTED: &str = "(redacted)";
const WRITE_EVERY: Duration = Duration::from_secs(1);
const WRITE_LINES: usize = 200;
const PRUNE_CHUNK: i64 = 5000;
const OLD_AGENT_WAIT: Duration = Duration::from_secs(600);
const BACKOFF_FIRST: Duration = Duration::from_secs(5);
const BACKOFF_MAX: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub at: i64,
    pub level: &'static str,
    pub component: String,
    pub ids: Map<String, Value>,
    pub msg: String,
    pub fields: Map<String, Value>,
}

pub struct Feed {
    rx: mpsc::Receiver<Line>,
    dropped: Arc<AtomicU64>,
}

impl Feed {
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn drain(&mut self) -> Vec<Line> {
        let mut out = Vec::new();
        while let Ok(l) = self.rx.try_recv() {
            out.push(l);
        }
        out
    }
}

pub struct AppLogLayer {
    tx: mpsc::Sender<Line>,
    dropped: Arc<AtomicU64>,
}

pub fn channel_sized(size: usize) -> (AppLogLayer, Feed) {
    let (tx, rx) = mpsc::channel(size);
    let dropped = Arc::new(AtomicU64::new(0));
    (AppLogLayer { tx, dropped: dropped.clone() }, Feed { rx, dropped })
}

pub fn channel() -> (AppLogLayer, Feed) {
    channel_sized(QUEUE)
}

pub fn filter() -> tracing_subscriber::filter::Targets {
    tracing_subscriber::filter::Targets::new().with_target(TARGET, tracing::level_filters::LevelFilter::INFO)
}

pub fn code(value: &str) -> String {
    let ok = !value.is_empty() && value.len() <= 64 && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'));
    if ok { value.to_string() } else { REDACTED.to_string() }
}

pub fn route_code(value: &str) -> String {
    let path = value.split_once(' ').map(|(_, p)| p).unwrap_or(value);
    let ok = value.len() <= 96 && path.starts_with("/api/") && path.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'{' | b'}' | b'_' | b'-' | b'.')) && value.matches(' ').count() <= 1;
    if ok { value.to_string() } else { REDACTED.to_string() }
}

fn now_ms() -> i64 {
    crate::db::now_ms()
}

#[derive(Default)]
struct Visitor {
    msg: String,
    component: String,
    ids: Map<String, Value>,
    fields: Map<String, Value>,
}

impl Visitor {
    fn text(&mut self, name: &str, value: &str) {
        match name {
            "message" => self.msg = value.chars().take(200).collect(),
            "component" => self.component = code(value),
            "route" => {
                self.fields.insert("route".to_string(), Value::String(route_code(value)));
            }
            n if ID_KEYS.contains(&n) => {
                self.ids.insert(n.to_string(), Value::String(code(value)));
            }
            n => {
                self.fields.insert(n.to_string(), Value::String(code(value)));
            }
        }
    }

    fn number(&mut self, name: &str, value: Value) {
        if ID_KEYS.contains(&name) {
            self.ids.insert(name.to_string(), Value::String(value.to_string()));
        } else if name != "message" && name != "component" {
            self.fields.insert(name.to_string(), value);
        }
    }
}

impl Visit for Visitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.text(field.name(), value);
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.number(field.name(), json!(value));
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.number(field.name(), json!(value));
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.number(field.name(), json!(value));
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.number(field.name(), json!(value));
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.text(field.name(), &format!("{value:?}"));
    }
}

fn level_name(level: &Level) -> &'static str {
    match *level {
        Level::ERROR => "error",
        Level::WARN => "warn",
        _ => "info",
    }
}

impl<S: Subscriber> Layer<S> for AppLogLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        if meta.target() != TARGET || *meta.level() > Level::INFO {
            return;
        }
        let mut v = Visitor::default();
        event.record(&mut v);
        let line = Line {
            at: now_ms(),
            level: level_name(meta.level()),
            component: if v.component.is_empty() { "app".into() } else { v.component },
            ids: v.ids,
            msg: v.msg,
            fields: v.fields,
        };
        if self.tx.try_send(line).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn row_of(line: &Line) -> Row {
    Row {
        id: 0,
        at: line.at,
        level: line.level.to_string(),
        component: line.component.clone(),
        ids: Value::Object(line.ids.clone()).to_string(),
        msg: line.msg.clone(),
        fields: Value::Object(line.fields.clone()).to_string(),
    }
}

fn dropped_row(n: u64) -> Row {
    row_of(&Line { at: now_ms(), level: "warn", component: "applog".into(), ids: Map::new(), msg: "lines dropped".into(), fields: Map::from_iter([("n".to_string(), json!(n))]) })
}

async fn flush(pool: &crate::db::Pool, lines: &[Line], dropped: &AtomicU64) {
    let mut rows = Vec::with_capacity(lines.len() + 1);
    let n = dropped.swap(0, Ordering::Relaxed);
    if n > 0 {
        rows.push(dropped_row(n));
    }
    rows.extend(lines.iter().map(row_of));
    if let Err(e) = q::insert_batch(pool, &rows).await {
        tracing::warn!(error = %e, lines = rows.len(), "app logs could not be written");
        dropped.fetch_add(lines.len() as u64 + n, Ordering::Relaxed);
    }
}

pub async fn drain(pool: &crate::db::Pool, feed: &mut Feed) {
    let lines = feed.drain();
    flush(pool, &lines, &feed.dropped).await;
}

pub fn spawn_writer(pool: crate::db::Pool, mut feed: Feed) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(first) = feed.rx.recv().await {
            let mut batch = vec![first];
            let deadline = tokio::time::Instant::now() + WRITE_EVERY;
            while batch.len() < WRITE_LINES {
                match tokio::time::timeout_at(deadline, feed.rx.recv()).await {
                    Ok(Some(l)) => batch.push(l),
                    _ => break,
                }
            }
            flush(&pool, &batch, &feed.dropped).await;
        }
    })
}

#[derive(Clone, Debug)]
pub struct Target {
    pub url: String,
    pub key: String,
    pub timeout: Duration,
}

pub fn dsn_key(dsn: &str) -> Option<String> {
    let rest = dsn.trim().split_once("://")?.1;
    let userinfo = rest.split_once('@')?.0;
    let key = userinfo.split(':').next()?;
    if key.is_empty() { None } else { Some(key.to_string()) }
}

pub fn load_target(config: &crate::config::Config) -> Option<Target> {
    let base = config.ciel_logs.clone()?;
    let key = dsn_key(&std::fs::read_to_string(&config.dsn_path).ok()?)?;
    Some(Target { url: format!("{}/api/v1/logs", base.trim_end_matches('/')), key, timeout: Duration::from_secs(3) })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Idle,
    Sent { rows: usize, full: bool },
    RateLimited(Duration),
    OldAgent,
    TooLarge,
    Rejected,
    Failed,
}

pub fn batch_body(stream: &str, rows: &[Row]) -> Value {
    let lines: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "seq": r.id,
                "at": r.at,
                "level": r.level,
                "component": r.component,
                "ids": serde_json::from_str::<Value>(&r.ids).unwrap_or_else(|_| json!({})),
                "msg": r.msg,
                "fields": serde_json::from_str::<Value>(&r.fields).unwrap_or_else(|_| json!({})),
            })
        })
        .collect();
    json!({"app": "nier", "stream": stream, "lines": lines})
}

pub fn fit(stream: &str, mut rows: Vec<Row>) -> (Value, Vec<Row>) {
    loop {
        let body = batch_body(stream, &rows);
        if rows.len() <= 1 || body.to_string().len() <= BATCH_BYTES {
            return (body, rows);
        }
        rows.truncate(rows.len() / 2);
    }
}

pub fn retry_after(value: Option<&str>) -> Duration {
    Duration::from_secs(value.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(60).clamp(1, 3600))
}

pub async fn ship_once(pool: &crate::db::Pool, client: &reqwest::Client, target: &Target, limit: usize) -> Outcome {
    let Ok((stream, cursor)) = q::state(pool).await else { return Outcome::Failed };
    let Ok(rows) = q::after(pool, cursor, limit as i64).await else { return Outcome::Failed };
    if rows.is_empty() {
        return Outcome::Idle;
    }
    let (body, rows) = fit(&stream, rows);
    let last = rows.last().map(|r| r.id).unwrap_or(cursor);
    let sent = client.post(&target.url).timeout(target.timeout).header("X-Ciel-Key", &target.key).json(&body).send().await;
    let res = match sent {
        Ok(r) => r,
        Err(_) => return Outcome::Failed,
    };
    let status = res.status().as_u16();
    match status {
        200 => {
            if q::set_shipped(pool, last).await.is_err() {
                return Outcome::Failed;
            }
            Outcome::Sent { rows: rows.len(), full: rows.len() >= limit }
        }
        429 => Outcome::RateLimited(retry_after(res.headers().get("retry-after").and_then(|v| v.to_str().ok()))),
        404 => Outcome::OldAgent,
        413 => Outcome::TooLarge,
        400 => {
            let _ = q::set_shipped(pool, last).await;
            tracing::warn!(target: "applog", component = "applog", n = rows.len(), "batch rejected by the agent");
            Outcome::Rejected
        }
        _ => Outcome::Failed,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    pub delay: Duration,
    pub backoff: Duration,
    pub limit: usize,
}

pub fn pace(outcome: &Outcome, prev: Pace) -> Pace {
    let ok = Pace { delay: SHIP_EVERY, backoff: BACKOFF_FIRST, limit: BATCH_LINES };
    match outcome {
        Outcome::Idle => ok,
        Outcome::Sent { full: true, .. } => Pace { delay: Duration::from_millis(100), ..ok },
        Outcome::Sent { .. } => ok,
        Outcome::RateLimited(d) => Pace { delay: *d, ..prev },
        Outcome::OldAgent => Pace { delay: OLD_AGENT_WAIT, ..prev },
        Outcome::TooLarge => Pace { delay: Duration::from_millis(100), limit: (prev.limit / 2).max(1), ..prev },
        Outcome::Rejected => Pace { delay: Duration::from_millis(100), ..prev },
        Outcome::Failed => Pace { delay: prev.backoff, backoff: (prev.backoff * 2).min(BACKOFF_MAX), limit: prev.limit },
    }
}

pub fn spawn_shipper(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let client = reqwest::Client::new();
        let mut p = Pace { delay: SHIP_EVERY, backoff: BACKOFF_FIRST, limit: BATCH_LINES };
        loop {
            tokio::time::sleep(p.delay).await;
            let Some(target) = load_target(&state.config) else {
                p = Pace { delay: Duration::from_secs(60), ..p };
                continue;
            };
            let outcome = ship_once(&state.pool, &client, &target, p.limit).await;
            p = pace(&outcome, p);
        }
    })
}

pub async fn prune(state: &AppState, now: i64) -> ServiceResult<u64> {
    let cutoff = now - state.config.log_days * 24 * 3600 * 1000;
    let lost = q::unshipped_older_than(&state.pool, cutoff).await?;
    let mut total = 0;
    loop {
        let n = q::delete_older_than(&state.pool, cutoff, PRUNE_CHUNK).await?;
        total += n;
        if n < PRUNE_CHUNK as u64 {
            break;
        }
        tokio::task::yield_now().await;
    }
    if lost > 0 {
        tracing::warn!(target: "applog", component = "applog", n = lost, "unshipped lines lost");
    }
    if total > 0 {
        tracing::info!(target: "applog", component = "upkeep", removed = total, "app logs pruned");
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    fn capture(size: usize, emit: impl FnOnce()) -> (Vec<Line>, u64) {
        let (layer, mut feed) = channel_sized(size);
        let sub = tracing_subscriber::registry().with(layer.with_filter(filter()));
        tracing::subscriber::with_default(sub, emit);
        let lines = feed.drain();
        (lines, feed.dropped())
    }

    #[test]
    fn an_applog_event_becomes_a_line_with_ids_and_fields() {
        let (lines, _) = capture(8, || {
            tracing::info!(target: "applog", component = "workers", topic = 14, thread = 22, worker = 7, session = %"c1e2-ff", ms = 1834, engine = "claude", "worker ready");
        });
        assert_eq!(lines.len(), 1);
        let l = &lines[0];
        assert_eq!(l.level, "info");
        assert_eq!(l.component, "workers");
        assert_eq!(l.msg, "worker ready");
        assert_eq!(l.ids["topic"], "14");
        assert_eq!(l.ids["thread"], "22");
        assert_eq!(l.ids["session"], "c1e2-ff");
        assert_eq!(l.fields["ms"], 1834);
        assert_eq!(l.fields["engine"], "claude");
    }

    #[test]
    fn other_targets_and_debug_events_are_ignored() {
        let (lines, _) = capture(8, || {
            tracing::info!("plain");
            tracing::warn!(target: "other", "other");
            tracing::debug!(target: "applog", component = "x", "debug");
            tracing::error!(target: "applog", component = "x", "boom");
        });
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].level, "error");
    }

    #[test]
    fn values_that_are_not_short_codes_are_redacted() {
        let (lines, _) = capture(8, || {
            tracing::info!(target: "applog", component = "workers", thread = "my secret topic", path = "/home/user/x", reason = "idle", "worker stop");
        });
        let l = &lines[0];
        assert_eq!(l.ids["thread"], REDACTED);
        assert_eq!(l.fields["path"], REDACTED);
        assert_eq!(l.fields["reason"], "idle");
    }

    #[test]
    fn a_full_queue_drops_and_counts_without_blocking() {
        let started = std::time::Instant::now();
        let (lines, dropped) = capture(4, || {
            for i in 0..20_000u64 {
                tracing::info!(target: "applog", component = "t", n = i, "x");
            }
        });
        assert_eq!(lines.len(), 4);
        assert_eq!(dropped, 19_996);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_route_is_a_pattern_never_a_filled_in_path() {
        assert_eq!(route_code("POST /api/agent/items/{id}/close"), "POST /api/agent/items/{id}/close");
        assert_eq!(route_code("POST /api/agent/topics/my topic/rename"), REDACTED);
        assert_eq!(route_code("/etc/passwd"), REDACTED);
        assert_eq!(route_code("POST /home/x"), REDACTED);
    }

    #[test]
    fn code_accepts_ids_and_refuses_text() {
        assert_eq!(code("abc-1.2:x_y"), "abc-1.2:x_y");
        assert_eq!(code("has space"), REDACTED);
        assert_eq!(code(""), REDACTED);
        assert_eq!(code(&"a".repeat(65)), REDACTED);
        assert_eq!(code("/a/b"), REDACTED);
    }

    #[test]
    fn the_dsn_key_is_the_userinfo_without_a_secret() {
        assert_eq!(dsn_key("http://abc123@127.0.0.1:8743/23\n"), Some("abc123".into()));
        assert_eq!(dsn_key("https://abc:secret@host/1"), Some("abc".into()));
        assert_eq!(dsn_key("http://host/1"), None);
        assert_eq!(dsn_key("nonsense"), None);
    }

    #[test]
    fn pacing_follows_the_plan() {
        let base = Pace { delay: SHIP_EVERY, backoff: BACKOFF_FIRST, limit: BATCH_LINES };
        assert_eq!(pace(&Outcome::Idle, base).delay, SHIP_EVERY);
        assert_eq!(pace(&Outcome::Sent { rows: 500, full: true }, base).delay, Duration::from_millis(100));
        assert_eq!(pace(&Outcome::RateLimited(Duration::from_secs(60)), base).delay, Duration::from_secs(60));
        assert_eq!(pace(&Outcome::OldAgent, base).delay, Duration::from_secs(600));
        assert_eq!(pace(&Outcome::TooLarge, base).limit, 250);
        let mut p = base;
        let mut seen = Vec::new();
        for _ in 0..8 {
            p = pace(&Outcome::Failed, p);
            seen.push(p.delay.as_secs());
        }
        assert_eq!(seen, vec![5, 10, 20, 40, 80, 160, 300, 300]);
        assert_eq!(pace(&Outcome::Sent { rows: 1, full: false }, p).backoff, BACKOFF_FIRST);
    }

    #[test]
    fn retry_after_defaults_to_a_minute() {
        assert_eq!(retry_after(Some("30")), Duration::from_secs(30));
        assert_eq!(retry_after(None), Duration::from_secs(60));
        assert_eq!(retry_after(Some("x")), Duration::from_secs(60));
    }

    #[test]
    fn a_batch_is_cut_to_fit_the_body_limit() {
        let rows: Vec<Row> = (1..=500).map(|i| Row { id: i, at: 1, level: "info".into(), component: "c".into(), ids: "{}".into(), msg: "m".repeat(190), fields: "{}".into() }).collect();
        let (body, kept) = fit("s", rows);
        assert!(body.to_string().len() <= BATCH_BYTES);
        assert_eq!(body["lines"].as_array().unwrap().len(), kept.len());
        assert!(!kept.is_empty());
    }
}
