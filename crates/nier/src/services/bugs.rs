use crate::AppState;
use crate::db::{bugs as q, now_ms};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BugKind {
    WorkerDied,
    WorkerOrphan,
    WorkerStuck,
    WorkerStartBlocked,
    ReposUntrusted,
    TwoWorkersOneThread,
    BootstrapNoHandoff,
    HandoffStale,
    TranscriptUnknownType,
    TranscriptUnreadable,
    MessageNotDelivered,
    PermissionHookLost,
    ButtonUnknown,
    ButtonFromUnknownWorker,
    AnswerFromWorker,
    ClientTokenFromAgent,
    DbWriteFailed,
    StreamStalled,
    AgentRouteFailed,
    CompactNoBoundary,
    DeliveryFailed,
    HeldFlushedLate,
    LimitsUnavailable,
    EngineWordingDrift,
    WorkerAttachFailed,
}

impl BugKind {
    pub fn name(self) -> &'static str {
        match self {
            BugKind::WorkerDied => "WorkerDied",
            BugKind::WorkerOrphan => "WorkerOrphan",
            BugKind::WorkerStuck => "WorkerStuck",
            BugKind::WorkerStartBlocked => "WorkerStartBlocked",
            BugKind::ReposUntrusted => "ReposUntrusted",
            BugKind::TwoWorkersOneThread => "TwoWorkersOneThread",
            BugKind::BootstrapNoHandoff => "BootstrapNoHandoff",
            BugKind::HandoffStale => "HandoffStale",
            BugKind::TranscriptUnknownType => "TranscriptUnknownType",
            BugKind::TranscriptUnreadable => "TranscriptUnreadable",
            BugKind::MessageNotDelivered => "MessageNotDelivered",
            BugKind::PermissionHookLost => "PermissionHookLost",
            BugKind::ButtonUnknown => "ButtonUnknown",
            BugKind::ButtonFromUnknownWorker => "ButtonFromUnknownWorker",
            BugKind::AnswerFromWorker => "AnswerFromWorker",
            BugKind::ClientTokenFromAgent => "ClientTokenFromAgent",
            BugKind::DbWriteFailed => "DbWriteFailed",
            BugKind::StreamStalled => "StreamStalled",
            BugKind::AgentRouteFailed => "AgentRouteFailed",
            BugKind::CompactNoBoundary => "CompactNoBoundary",
            BugKind::DeliveryFailed => "DeliveryFailed",
            BugKind::HeldFlushedLate => "HeldFlushedLate",
            BugKind::LimitsUnavailable => "LimitsUnavailable",
            BugKind::EngineWordingDrift => "EngineWordingDrift",
            BugKind::WorkerAttachFailed => "WorkerAttachFailed",
        }
    }

    pub fn fingerprint(self, discriminator: Option<&str>) -> String {
        match discriminator {
            Some(d) => format!("nier:{}:{d}", self.name()),
            None => format!("nier:{}", self.name()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BugContext {
    pub fields: Vec<(String, String)>,
}

impl BugContext {
    pub fn with(mut self, key: &str, value: impl ToString) -> Self {
        self.fields.push((key.to_string(), value.to_string()));
        self
    }

    fn suffix(&self) -> String {
        if self.fields.is_empty() {
            return String::new();
        }
        format!(" [{}]", self.fields.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", "))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BugReport {
    pub kind: BugKind,
    pub fingerprint: String,
    pub message: String,
    pub count: i64,
    pub context: BugContext,
}

pub trait BugSink: Send + Sync {
    fn report(&self, report: &BugReport);
}

pub struct LogSink;

impl BugSink for LogSink {
    fn report(&self, report: &BugReport) {
        tracing::warn!(kind = report.kind.name(), fingerprint = %report.fingerprint, count = report.count, message = %report.message, "bug");
    }
}

#[derive(Default)]
pub struct MemorySink {
    pub reports: Mutex<Vec<BugReport>>,
}

impl MemorySink {
    pub fn kinds(&self) -> Vec<BugKind> {
        self.reports.lock().unwrap().iter().map(|r| r.kind).collect()
    }

    pub fn count_of(&self, kind: BugKind) -> usize {
        self.kinds().into_iter().filter(|k| *k == kind).count()
    }
}

impl BugSink for MemorySink {
    fn report(&self, report: &BugReport) {
        self.reports.lock().unwrap().push(report.clone());
    }
}

fn log_occurrence(kind: BugKind, fingerprint: &str, count: i64, context: &BugContext) {
    let get = |names: &[&str]| context.fields.iter().find(|(k, _)| names.contains(&k.as_str())).map(|(_, v)| v.as_str());
    tracing::error!(
        target: "applog",
        component = "bugs",
        bug = fingerprint,
        thread = get(&["thread_id", "thread"]),
        topic = get(&["topic_id"]),
        worker = get(&["worker_id", "worker"]),
        session = get(&["session"]),
        event = get(&["event_id", "event"]),
        pending = get(&["pending_id", "pending"]),
        kind = kind.name(),
        count,
        "bug"
    );
}

pub async fn report(state: &AppState, kind: BugKind, discriminator: Option<&str>, message: &str) {
    report_with(state, kind, discriminator, message, BugContext::default()).await
}

pub async fn report_with(state: &AppState, kind: BugKind, discriminator: Option<&str>, message: &str, context: BugContext) {
    if state.config.mirror {
        tracing::warn!(kind = kind.name(), message = %message, "bug (mirror, not recorded)");
        return;
    }
    let fingerprint = kind.fingerprint(discriminator);
    let now = now_ms();
    let recorded = match q::record(&state.pool, &fingerprint, kind.name(), now).await {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(error = %e, kind = kind.name(), "bug could not be recorded");
            return;
        }
    };
    log_occurrence(kind, &fingerprint, recorded.count, &context);
    if !should_send(now, recorded.last_reported, state.config.bug_repeat_secs) {
        return;
    }
    state.sink.report(&BugReport { kind, fingerprint: fingerprint.clone(), message: format!("{message}{}", context.suffix()), count: recorded.count, context });
    if let Err(e) = q::mark_reported(&state.pool, &fingerprint, now).await {
        tracing::error!(error = %e, "bug report time could not be stored");
    }
}

pub async fn report_each(state: &AppState, kind: BugKind, message: &str, context: BugContext) {
    if state.config.mirror {
        tracing::warn!(kind = kind.name(), message = %message, "bug (mirror, not recorded)");
        return;
    }
    let fingerprint = kind.fingerprint(None);
    let now = now_ms();
    let count = match q::record(&state.pool, &fingerprint, kind.name(), now).await {
        Ok(r) => r.count,
        Err(e) => {
            tracing::error!(error = %e, kind = kind.name(), "bug could not be recorded");
            return;
        }
    };
    log_occurrence(kind, &fingerprint, count, &context);
    state.sink.report(&BugReport { kind, fingerprint: fingerprint.clone(), message: format!("{message}{}", context.suffix()), count, context });
    if let Err(e) = q::mark_reported(&state.pool, &fingerprint, now).await {
        tracing::error!(error = %e, "bug report time could not be stored");
    }
}

pub fn should_send(now_ms: i64, last_reported_ms: i64, repeat_secs: i64) -> bool {
    last_reported_ms == 0 || now_ms - last_reported_ms >= repeat_secs * 1000
}

pub struct SentrySink {
    client: std::sync::Arc<sentry::Client>,
}

impl SentrySink {
    pub fn new(dsn: &str) -> Result<Self, String> {
        let mut options = sentry::ClientOptions::default();
        options.dsn = Some(dsn.parse().map_err(|e| format!("bad dsn: {e}"))?);
        options.release = Some(format!("nier@{}", env!("CARGO_PKG_VERSION")).into());
        options.environment = Some("production".into());
        options.send_default_pii = false;
        options.max_breadcrumbs = 0;
        Ok(Self { client: std::sync::Arc::new(sentry::Client::from(sentry::apply_defaults(options))) })
    }

    pub fn flush(&self, timeout: std::time::Duration) -> bool {
        self.client.flush(Some(timeout))
    }
}

impl BugSink for SentrySink {
    fn report(&self, report: &BugReport) {
        let mut event = sentry::protocol::Event::new();
        event.level = sentry::Level::Error;
        event.message = Some(format!("{}: {}", report.kind.name(), report.message));
        event.fingerprint = vec![std::borrow::Cow::Owned(report.fingerprint.clone())].into();
        event.tags.insert("kind".into(), report.kind.name().into());
        event.extra.insert("count".into(), report.count.into());
        for (k, v) in &report.context.fields {
            event.extra.insert(k.clone(), v.clone().into());
        }
        for (name, value) in id_tags(&report.context) {
            event.tags.insert(name.into(), value);
        }
        self.client.capture_event(event, None);
    }
}

pub fn id_tags(context: &BugContext) -> Vec<(&'static str, String)> {
    context
        .fields
        .iter()
        .filter_map(|(k, v)| {
            let short = k.strip_suffix("_id").unwrap_or(k);
            crate::services::applog::ID_KEYS.iter().find(|n| **n == short).map(|n| (*n, v.clone()))
        })
        .collect()
}

pub fn load_sink(dsn_path: &std::path::Path) -> std::sync::Arc<dyn BugSink> {
    match std::fs::read_to_string(dsn_path) {
        Ok(dsn) => match SentrySink::new(dsn.trim()) {
            Ok(sink) => std::sync::Arc::new(sink),
            Err(e) => {
                tracing::warn!(error = %e, "ciel dsn is invalid, bugs go to the log only");
                std::sync::Arc::new(LogSink)
            }
        },
        Err(_) => {
            tracing::warn!(path = %dsn_path.display(), "no ciel dsn, bugs go to the log only");
            std::sync::Arc::new(LogSink)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_window() {
        assert!(should_send(5_000, 0, 3600));
        assert!(!should_send(5_000, 1_000, 3600));
        assert!(should_send(3_601_000, 1_000, 3600));
        assert!(should_send(1_000, 1_000, 0));
    }

    #[test]
    fn fingerprints_are_stable_and_split_by_discriminator() {
        assert_eq!(BugKind::WorkerDied.fingerprint(None), "nier:WorkerDied");
        assert_eq!(BugKind::TranscriptUnknownType.fingerprint(Some("foo")), "nier:TranscriptUnknownType:foo");
        assert_ne!(BugKind::TranscriptUnknownType.fingerprint(Some("a")), BugKind::TranscriptUnknownType.fingerprint(Some("b")));
    }

    #[test]
    fn context_ids_become_tags_named_like_line_ids() {
        let c = BugContext::default().with("thread_id", 102).with("worker_id", 7).with("cause", "gone").with("pending", 3);
        assert_eq!(id_tags(&c), vec![("thread", "102".to_string()), ("worker", "7".to_string()), ("pending", "3".to_string())]);
    }
}
