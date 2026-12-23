use crate::db;
use crate::util::sync::lock;
use crate::util::time::now_ms;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, Serialize, ToSchema, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum BootStep {
    Open,
    Backup,
    Migrate,
    Startup,
}

#[derive(Clone, Copy, Debug, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HealthPhase {
    Migrating,
    Ready,
}

struct Current {
    step: BootStep,
    since: i64,
    backup: Option<(PathBuf, u64)>,
    pending: Vec<i64>,
}

pub struct BootStatus(Mutex<Current>);

impl Default for BootStatus {
    fn default() -> Self {
        Self(Mutex::new(Current { step: BootStep::Open, since: now_ms(), backup: None, pending: Vec::new() }))
    }
}

pub struct BootView {
    pub step: BootStep,
    pub since: i64,
    pub done: Option<u64>,
    pub total: Option<u64>,
    pub pending: Vec<i64>,
    pub io: Option<u64>,
}

impl BootStatus {
    pub fn report(&self, stage: db::Stage) {
        let mut cur = lock(&self.0);
        cur.since = now_ms();
        match stage {
            db::Stage::Open => cur.step = BootStep::Open,
            db::Stage::Backup { dest, total, pending } => {
                cur.step = BootStep::Backup;
                cur.backup = Some((dest, total));
                cur.pending = pending;
            }
            db::Stage::Migrate { pending } => {
                cur.step = BootStep::Migrate;
                cur.pending = pending;
            }
        }
    }

    pub fn startup(&self) {
        let mut cur = lock(&self.0);
        cur.step = BootStep::Startup;
        cur.since = now_ms();
    }

    pub fn view(&self) -> BootView {
        let cur = lock(&self.0);
        let copy = cur.backup.as_ref().filter(|_| cur.step == BootStep::Backup);
        BootView {
            step: cur.step,
            since: cur.since,
            done: copy.map(|(dest, _)| std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0)),
            total: copy.map(|(_, total)| *total),
            pending: cur.pending.clone(),
            io: storage_io(),
        }
    }
}

pub fn storage_io() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/io").ok()?;
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.trim().parse::<u64>().ok());
    Some(field("read_bytes:")? + field("write_bytes:")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_progress_is_the_size_of_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("copy");
        let boot = BootStatus::default();
        boot.report(db::Stage::Backup { dest: dest.clone(), total: 1000, pending: vec![43] });
        let v = boot.view();
        assert_eq!((v.step, v.done, v.total, v.pending), (BootStep::Backup, Some(0), Some(1000), vec![43]));
        std::fs::write(&dest, vec![0u8; 300]).unwrap();
        let v = boot.view();
        assert_eq!((v.done, v.total), (Some(300), Some(1000)));
        boot.report(db::Stage::Migrate { pending: vec![43] });
        let v = boot.view();
        assert_eq!((v.step, v.done, v.total), (BootStep::Migrate, None, None));
    }

    #[test]
    fn storage_io_reads_proc() {
        assert!(storage_io().is_some());
    }
}
