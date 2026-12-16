use crate::AppState;
use crate::db::events as events_q;
use crate::db::now_ms;
use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::{self, Append};
use crate::services::stream::StreamMsg;
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use utoipa::ToSchema;

pub const FULL_BELOW: u64 = 256 << 20;
pub const LOW_BELOW: u64 = 5 << 30;
pub const DISK_POLL: Duration = Duration::from_secs(5);
pub const RECOVER_PROBES: u32 = 3;

pub trait DiskProbe: Send + Sync {
    fn free_bytes(&self, path: &Path) -> std::io::Result<(u64, u64)>;
}

pub struct StatvfsProbe;

impl DiskProbe for StatvfsProbe {
    fn free_bytes(&self, path: &Path) -> std::io::Result<(u64, u64)> {
        let s = rustix::fs::statvfs(path)?;
        Ok((s.f_fsid, s.f_bavail.saturating_mul(s.f_frsize)))
    }
}

pub struct FakeDiskProbe {
    free: Mutex<u64>,
    paths: Mutex<HashMap<PathBuf, (u64, u64)>>,
}

impl FakeDiskProbe {
    pub fn new(free: u64) -> Self {
        Self { free: Mutex::new(free), paths: Mutex::new(HashMap::new()) }
    }

    pub fn set_free(&self, free: u64) {
        *self.free.lock().unwrap() = free;
    }

    pub fn set_path(&self, path: &Path, fsid: u64, free: u64) {
        self.paths.lock().unwrap().insert(path.to_path_buf(), (fsid, free));
    }
}

impl DiskProbe for FakeDiskProbe {
    fn free_bytes(&self, path: &Path) -> std::io::Result<(u64, u64)> {
        if let Some(v) = self.paths.lock().unwrap().get(path) {
            return Ok(*v);
        }
        Ok((0, *self.free.lock().unwrap()))
    }
}

#[derive(Clone, Debug, Default, Serialize, ToSchema)]
pub struct DiskView {
    pub full: bool,
    pub low: bool,
    pub free_bytes: u64,
    pub path: String,
}

#[derive(Clone, Debug, Default)]
pub struct DiskStatus {
    pub full: bool,
    pub low: bool,
    pub free_bytes: u64,
    pub path: String,
    pub since: Option<i64>,
}

impl DiskStatus {
    pub fn view(&self) -> DiskView {
        DiskView { full: self.full, low: self.low, free_bytes: self.free_bytes, path: self.path.clone() }
    }
}

pub struct Watch {
    probe: Arc<dyn DiskProbe>,
    status: Mutex<DiskStatus>,
    affected: Mutex<BTreeSet<i64>>,
    good_probes: Mutex<u32>,
}

impl Watch {
    pub fn new(probe: Arc<dyn DiskProbe>) -> Self {
        Self { probe, status: Mutex::new(DiskStatus::default()), affected: Mutex::new(BTreeSet::new()), good_probes: Mutex::new(0) }
    }

    pub fn status(&self) -> DiskStatus {
        self.status.lock().unwrap().clone()
    }

    pub fn is_full(&self) -> bool {
        self.status.lock().unwrap().full
    }

    pub fn ensure_room(&self) -> ServiceResult<()> {
        let s = self.status.lock().unwrap();
        if s.full && s.free_bytes >= FULL_BELOW {
            Err(ServiceError::DiskFull(format!("disk was full; space is back ({} MB free on {}), Nier resumes in a few seconds", s.free_bytes >> 20, s.path)))
        } else if s.full {
            Err(ServiceError::DiskFull(format!("disk full: {} MB free on {}; free space, Nier resumes by itself", s.free_bytes >> 20, s.path)))
        } else {
            Ok(())
        }
    }
}

fn watched_paths(state: &AppState) -> Vec<PathBuf> {
    let c = &state.config;
    let mut all: Vec<PathBuf> = c.db_path.parent().map(Path::to_path_buf).into_iter().collect();
    all.extend([c.topics_dir.clone(), c.scratch_dir.clone(), c.claude_projects_dir.clone(), c.pi_sessions_dir.clone()]);
    all.extend(c.codex_sessions_dirs.iter().cloned());
    all
}

/// Probes every watched filesystem once and publishes a `disk` message when the full or low flag changes.
pub async fn check_once(state: &AppState) {
    let probe = state.disk.probe.clone();
    let paths = watched_paths(state);
    let probed =
        tokio::task::spawn_blocking(move || paths.into_iter().filter(|p| p.exists()).map(|p| (probe.free_bytes(&p), p)).collect::<Vec<_>>()).await.unwrap();
    let mut seen = Vec::new();
    let mut worst: Option<(u64, String)> = None;
    for (result, path) in probed {
        match result {
            Ok((fsid, free)) => {
                if fsid != 0 && seen.contains(&fsid) {
                    continue;
                }
                seen.push(fsid);
                if worst.as_ref().is_none_or(|(w, _)| free < *w) {
                    worst = Some((free, path.display().to_string()));
                }
            }
            Err(e) => tracing::warn!(path = %path.display(), "disk probe failed: {e}"),
        }
    }
    let Some((free, path)) = worst else { return };
    let full = {
        let mut good = state.disk.good_probes.lock().unwrap();
        if free < FULL_BELOW {
            *good = 0;
            true
        } else if state.disk.is_full() {
            *good += 1;
            *good < RECOVER_PROBES
        } else {
            false
        }
    };
    let low = full || free < LOW_BELOW;
    if full {
        let mut affected = state.disk.affected.lock().unwrap();
        affected.extend(state.workers.all().iter().filter(|r| crate::services::workers::turn_active(r)).map(|r| r.thread_id));
    }
    let (changed, was_full, since) = {
        let mut s = state.disk.status.lock().unwrap();
        let changed = s.full != full || s.low != low;
        let was_full = s.full;
        let since = s.since;
        if full && !was_full {
            s.since = Some(now_ms());
        } else if !full {
            s.since = None;
        }
        s.full = full;
        s.low = low;
        s.free_bytes = free;
        s.path = path.clone();
        (changed, was_full, since)
    };
    if !changed {
        return;
    }
    if full && !was_full {
        tracing::error!(free_bytes = free, path = %path, "disk full: agent replies cannot be saved");
    } else if was_full && !full {
        tracing::info!(free_bytes = free, path = %path, "disk space is back");
        note_lost_replies(state, since).await;
    }
    state.bus.send(StreamMsg::Disk { full, low, free_bytes: free, path });
}

fn stamp(ms: i64) -> String {
    let t = time::OffsetDateTime::from_unix_timestamp(ms / 1000).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", t.year(), u8::from(t.month()), t.day(), t.hour(), t.minute())
}

async fn note_lost_replies(state: &AppState, since: Option<i64>) {
    let start = since.unwrap_or_else(now_ms);
    let end = now_ms();
    if let Err(e) = events_q::mark_echo_lost(&state.pool, start - DISK_POLL.as_millis() as i64, end).await {
        tracing::warn!("messages sent during the disk outage were not marked: {e}");
    }
    for running in state.workers.all() {
        running.apply(crate::services::workers::WorkerEvent::Growth, end);
    }
    let threads = std::mem::take(&mut *state.disk.affected.lock().unwrap());
    let text = format!("Disk was full from {} to {} UTC: what the agent did meanwhile was not saved here; ask it to sum up.", stamp(start), stamp(end));
    for thread_id in threads {
        let note = Append {
            thread_id,
            kind: "notice",
            role: "system",
            body: json!({"text": text, "disk_full": {"from": start, "to": end}}),
            internal: false,
            source_uuid: None,
            ts: None,
        };
        if let Err(e) = conversation::append(state, note).await {
            tracing::warn!(thread_id, "could not note the disk outage: {e}");
        }
    }
}

pub fn spawn_disk_watch(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(DISK_POLL);
        loop {
            tick.tick().await;
            check_once(&state).await;
        }
    })
}
