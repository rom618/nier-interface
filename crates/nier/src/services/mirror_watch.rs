use crate::AppState;
use crate::db::Swap;
use crate::platform::files;
use crate::services::stream::StreamMsg;
use crate::util::time::unix_parts;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

pub const INTERVAL: Duration = Duration::from_secs(30);
const NEWER: &str = "the snapshot is at";
pub const WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Snapshot {
    as_of: AtomicI64,
}

impl Snapshot {
    pub fn as_of(&self) -> i64 {
        self.as_of.load(Ordering::Relaxed)
    }

    pub fn set(&self, ms: i64) {
        self.as_of.store(ms, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub inode: u64,
    pub mtime_ms: i64,
}

pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let (secs, nanos) = unix_parts(meta.modified().ok()?);
    Some(Stamp { inode: files::file_id(path).ok()?.file, mtime_ms: secs * 1000 + nanos / 1_000_000 })
}

pub fn changed(last: Option<Stamp>, now: Option<Stamp>) -> Option<Stamp> {
    match (last, now) {
        (Some(a), Some(b)) if a != b => Some(b),
        (None, Some(b)) => Some(b),
        _ => None,
    }
}

pub async fn ensure_known(pool: &crate::db::Pool) -> Result<(), String> {
    let applied = crate::db::applied_migration(pool).await.map_err(|e| format!("cannot read the snapshot's migrations: {e}"))?;
    let known = crate::db::known_migration();
    if applied > known {
        return Err(format!("{NEWER} migration {applied}, this binary knows up to {known}: build a newer nier"));
    }
    Ok(())
}

pub struct Watch {
    last: Option<Stamp>,
}

impl Watch {
    pub fn start(state: &AppState) -> Self {
        let last = stamp(&state.config.db_path);
        if let Some(s) = last {
            state.snapshot.set(s.mtime_ms);
        }
        Self { last }
    }

    pub fn poll(&mut self, state: &AppState, swap: &Swap) -> bool {
        let Some(new) = changed(self.last, stamp(&state.config.db_path)) else { return false };
        self.last = Some(new);
        swap.mark();
        state.snapshot.set(new.mtime_ms);
        state.bus.send(StreamMsg::Snapshot { as_of: new.mtime_ms });
        true
    }
}

pub async fn wait_for_db(state: &AppState, swap: &Swap, every: Duration) -> Result<(), String> {
    let mut unreadable = 0;
    loop {
        if state.config.db_path.exists() {
            match ensure_known(&state.pool).await {
                Ok(()) => return Ok(()),
                Err(e) if e.starts_with(NEWER) => return Err(e),
                Err(e) => {
                    unreadable += 1;
                    swap.mark();
                    if unreadable >= 12 {
                        return Err(e);
                    }
                }
            }
        }
        tokio::time::sleep(every).await;
    }
}

pub fn spawn(state: AppState, swap: Swap) -> tokio::task::JoinHandle<()> {
    let mut watch = Watch::start(&state);
    tokio::spawn(async move {
        if !state.config.db_path.exists() {
            tracing::warn!(path = %state.config.db_path.display(), "waiting for the first snapshot");
        }
        if let Err(e) = wait_for_db(&state, &swap, WAIT).await {
            tracing::error!(error = %e, "snapshot refused");
            std::process::exit(1);
        }
        if watch.last.is_none() {
            watch = Watch::start(&state);
        }
        loop {
            tokio::time::sleep(INTERVAL).await;
            if watch.poll(&state, &swap) {
                tracing::info!(as_of = state.snapshot.as_of(), "mirror snapshot replaced");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(inode: u64, mtime_ms: i64) -> Option<Stamp> {
        Some(Stamp { inode, mtime_ms })
    }

    #[test]
    fn a_new_inode_or_mtime_is_a_change_and_a_missing_file_is_not() {
        assert_eq!(changed(s(1, 10), s(1, 10)), None);
        assert_eq!(changed(s(1, 10), s(2, 10)), s(2, 10));
        assert_eq!(changed(s(1, 10), s(1, 20)), s(1, 20));
        assert_eq!(changed(None, s(1, 10)), s(1, 10));
        assert_eq!(changed(s(1, 10), None), None);
    }

    #[test]
    fn stamp_reads_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f");
        assert_eq!(stamp(&p), None);
        std::fs::write(&p, "x").unwrap();
        assert!(stamp(&p).unwrap().mtime_ms > 0);
    }
}
