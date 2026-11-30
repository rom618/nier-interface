use crate::AppState;
use crate::db::{bugs as q, now_ms};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BugKind {
    WorkerDied,
    WorkerOrphan,
    WorkerStuck,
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
    DbWriteFailed,
    StreamStalled,
}

impl BugKind {
    pub fn name(self) -> &'static str {
        match self {
            BugKind::WorkerDied => "WorkerDied",
            BugKind::WorkerOrphan => "WorkerOrphan",
            BugKind::WorkerStuck => "WorkerStuck",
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
            BugKind::DbWriteFailed => "DbWriteFailed",
            BugKind::StreamStalled => "StreamStalled",
        }
    }

    pub fn fingerprint(self, discriminator: Option<&str>) -> String {
        match discriminator {
            Some(d) => format!("nier:{}:{d}", self.name()),
            None => format!("nier:{}", self.name()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BugReport {
    pub kind: BugKind,
    pub fingerprint: String,
    pub message: String,
    pub count: i64,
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

pub async fn report(state: &AppState, kind: BugKind, discriminator: Option<&str>, message: &str) {
    let fingerprint = kind.fingerprint(discriminator);
    let now = now_ms();
    let recorded = match q::record(&state.pool, &fingerprint, kind.name(), now).await {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(error = %e, kind = kind.name(), "bug could not be recorded");
            return;
        }
    };
    let _ = recorded;
    state.sink.report(&BugReport { kind, fingerprint, message: message.to_string(), count: recorded.count });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_are_stable_and_split_by_discriminator() {
        assert_eq!(BugKind::WorkerDied.fingerprint(None), "nier:WorkerDied");
        assert_eq!(BugKind::TranscriptUnknownType.fingerprint(Some("foo")), "nier:TranscriptUnknownType:foo");
        assert_ne!(BugKind::TranscriptUnknownType.fingerprint(Some("a")), BugKind::TranscriptUnknownType.fingerprint(Some("b")));
    }
}
