use crate::AppState;
use crate::db::items::{self as items_q, By, NewItem, Owner};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::disk;
use crate::services::{items, topics};
use crate::services::ports::WorkerControl;
use crate::services::proc_use::{Holder, Holders};
use crate::services::scratch_remove::{Removal, holder_of_any, remove_build};
use crate::services::scratch_scan::{Kind, PROC, find, holders_of, last_used, repository_in, topic_dirs, tree_bytes};
use crate::services::scratch_sweep::{self, SweepEntry, SweepSkip};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use utoipa::ToSchema;

pub const LOW_DISK_START: u64 = 50 << 30;
pub const LOW_DISK_STOP: u64 = 80 << 30;
pub const TOPIC_TARGETS_MAX: u64 = 40 << 30;
pub const MIN_IDLE: Duration = Duration::from_secs(3600);
pub const LIVE_RECENT: Duration = Duration::from_secs(6 * 3600);
pub const SIZE_CHECK_EVERY: Duration = Duration::from_secs(3600);
pub const LOW_PASS_GAP: Duration = Duration::from_secs(600);
pub const URGENT_PASS_GAP: Duration = Duration::from_secs(60);
const WARNING: &str = "disk-full:";
const GIB: f64 = (1u64 << 30) as f64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Low,
    Urgent,
    Size,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub start: u64,
    pub stop: u64,
    pub urgent: u64,
    pub topic_max: u64,
    pub min_idle: Duration,
    pub live_recent: Duration,
}

impl Limits {
    pub const PROD: Limits = Limits { start: LOW_DISK_START, stop: LOW_DISK_STOP, urgent: disk::LOW_BELOW, topic_max: TOPIC_TARGETS_MAX, min_idle: MIN_IDLE, live_recent: LIVE_RECENT };
}

#[derive(Debug)]
pub struct Memory {
    pub last_pass: Option<Instant>,
    pub last_size_check: Instant,
    sizes: HashMap<PathBuf, (SystemTime, i64)>,
}

impl Memory {
    pub fn new(now: Instant) -> Self {
        Self { last_pass: None, last_size_check: now, sizes: HashMap::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hold {
    Free,
    Recent,
    LiveTopic,
    Process(Holder),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Free,
    Soft,
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub topic_id: i64,
    pub path: PathBuf,
    pub last_use: SystemTime,
    pub hold: Hold,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct LowDiskReport {
    pub mode: Mode,
    pub dry_run: bool,
    pub free_before: u64,
    pub freed: u64,
    pub removed: usize,
    pub not_needed: usize,
    pub kept_process: usize,
    pub kept_live: usize,
    pub kept_recent: usize,
    pub errors: usize,
    pub entries: Vec<SweepEntry>,
    pub skipped: Vec<SweepSkip>,
}

pub fn order(cands: &[Candidate], urgent: bool) -> Vec<(usize, Tier)> {
    let tier = |c: &Candidate| match c.hold {
        Hold::Free => Some(Tier::Free),
        Hold::Recent | Hold::LiveTopic => urgent.then_some(Tier::Soft),
        Hold::Process(_) => None,
    };
    let mut out: Vec<(usize, Tier)> = cands.iter().enumerate().filter_map(|(i, c)| Some((i, tier(c)?))).collect();
    out.sort_by(|(a, x), (b, y)| {
        (*x == Tier::Soft).cmp(&(*y == Tier::Soft)).then_with(|| cands[*a].last_use.cmp(&cands[*b].last_use)).then_with(|| cands[*a].path.cmp(&cands[*b].path))
    });
    out
}

pub fn due(free: u64, now: Instant, memory: &Memory, limits: &Limits) -> Option<Mode> {
    let waited = |gap: Duration| memory.last_pass.is_none_or(|t| now.saturating_duration_since(t) >= gap);
    if free < limits.urgent && waited(URGENT_PASS_GAP) {
        Some(Mode::Urgent)
    } else if free < limits.start && waited(LOW_PASS_GAP) {
        Some(Mode::Low)
    } else if now.saturating_duration_since(memory.last_size_check) >= SIZE_CHECK_EVERY {
        Some(Mode::Size)
    } else {
        None
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ServiceResult<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ServiceError::Internal(e.to_string()))
}

fn in_use_error(e: std::io::Error) -> ServiceError {
    ServiceError::Internal(format!("cannot tell what is in use: {e}"))
}

async fn free_of(state: &AppState) -> ServiceResult<u64> {
    let disk = state.disk.clone();
    let scratch = state.config.scratch_dir.clone();
    blocking(move || disk.free_of(&scratch)).await?.map_err(|e| ServiceError::Internal(format!("cannot read the free space: {e}")))
}

async fn live_topics(state: &AppState) -> ServiceResult<BTreeSet<i64>> {
    let mut out = BTreeSet::new();
    for id in state.active_threads() {
        if let Some(t) = topics_q::get_thread(&state.pool, id).await? {
            out.insert(t.topic_id);
        }
    }
    Ok(out)
}

fn hold_of(holder: Option<&Holder>, live: bool, idle: Duration, limits: &Limits) -> Hold {
    match holder {
        Some(h) => Hold::Process(h.clone()),
        None if live && idle < limits.live_recent => Hold::LiveTopic,
        None if idle < limits.min_idle => Hold::Recent,
        None => Hold::Free,
    }
}

struct Survey {
    cands: Vec<Candidate>,
    leftovers: Vec<Candidate>,
    unreadable: Vec<(i64, PathBuf)>,
    blind: usize,
}

fn survey(scratch: &Path, proc_root: &Path, live: &BTreeSet<i64>, now: SystemTime, limits: &Limits) -> std::io::Result<Survey> {
    let mut seen = Vec::new();
    let mut aside = Vec::new();
    let mut unreadable = Vec::new();
    for (topic_id, dir) in topic_dirs(scratch) {
        for found in find(&dir.join(crate::services::topic_files::WORK)) {
            if !matches!(found.kind, Kind::Target | Kind::Leftover) {
                continue;
            }
            match last_used(&found.path) {
                Some(last_use) if found.kind == Kind::Target => seen.push((topic_id, found.path, last_use)),
                Some(last_use) => aside.push((topic_id, found.path, last_use)),
                None => unreadable.push((topic_id, found.path)),
            }
        }
    }
    let paths: Vec<PathBuf> = seen.iter().chain(&aside).map(|(_, p, _)| p.clone()).collect();
    let Holders { held, unreadable: blind } = if paths.is_empty() { Holders::default() } else { holders_of(proc_root, scratch, &paths)? };
    let cands = seen
        .into_iter()
        .map(|(topic_id, path, last_use)| {
            let idle = now.duration_since(last_use).unwrap_or_default();
            let hold = hold_of(held.get(&path), live.contains(&topic_id), idle, limits);
            Candidate { topic_id, path, last_use, hold }
        })
        .collect();
    let leftovers = aside
        .into_iter()
        .map(|(topic_id, path, last_use)| {
            let hold = held.get(&path).map_or(Hold::Free, |h| Hold::Process(h.clone()));
            Candidate { topic_id, path, last_use, hold }
        })
        .collect();
    Ok(Survey { cands, leftovers, unreadable, blind })
}

struct Pass<'a, L> {
    live: L,
    proc_root: &'a Path,
    scratch: PathBuf,
    now: SystemTime,
    memory: &'a mut Memory,
    report: LowDiskReport,
    blocked: Vec<(Candidate, Holder)>,
}

impl<L: Fn() -> F, F: Future<Output = ServiceResult<BTreeSet<i64>>>> Pass<'_, L> {
    fn idle(&self, c: &Candidate) -> Duration {
        self.now.duration_since(c.last_use).unwrap_or_default()
    }

    fn skip(&mut self, topic_id: i64, dir: &Path, reason: &str) {
        self.report.skipped.push(SweepSkip { topic_id, path: dir.to_string_lossy().into_owned(), reason: reason.into() });
    }

    fn fail(&mut self, topic_id: i64, dir: &Path, e: &str) {
        self.report.errors += 1;
        self.skip(topic_id, dir, &format!("failed: {e}"));
    }

    fn keep(&mut self, c: &Candidate) {
        let reason = match &c.hold {
            Hold::Free => return,
            Hold::Process(h) => {
                self.report.kept_process += 1;
                h.reason()
            }
            Hold::LiveTopic => {
                self.report.kept_live += 1;
                format!("in use: agent working in this topic, used {} h ago", self.idle(c).as_secs() / 3600)
            }
            Hold::Recent => {
                self.report.kept_recent += 1;
                format!("used {} min ago", self.idle(c).as_secs() / 60)
            }
        };
        self.skip(c.topic_id, &c.path, &reason);
        if self.report.mode == Mode::Urgent
            && let Hold::Process(h) = &c.hold
        {
            self.warn_held(c, h);
        }
    }

    fn warn_held(&mut self, c: &Candidate, h: &Holder) {
        self.blocked.push((c.clone(), h.clone()));
        let path = c.path.to_string_lossy();
        tracing::warn!(target: "applog", component = "low_disk", topic = c.topic_id, path = %path, pid = h.pid, comm = %h.comm, how = h.how.label(), "build folder in use, not removed");
    }

    async fn size(&mut self, c: &Candidate) -> ServiceResult<u64> {
        let cached = self.memory.sizes.get(&c.path).filter(|(at, _)| *at == c.last_use).map(|(_, bytes)| *bytes);
        let bytes = match cached {
            Some(bytes) => bytes,
            None => {
                let owned = c.path.clone();
                let bytes = blocking(move || tree_bytes(&owned)).await?;
                self.memory.sizes.insert(c.path.clone(), (c.last_use, bytes));
                bytes
            }
        };
        Ok(u64::try_from(bytes).unwrap_or(0))
    }

    fn held_now(&mut self, c: &Candidate, h: &Holder) {
        self.report.kept_process += 1;
        self.skip(c.topic_id, &c.path, &h.reason());
        if self.report.mode == Mode::Urgent {
            self.warn_held(c, h);
        }
    }

    fn used_now(&mut self, c: &Candidate) {
        self.report.kept_recent += 1;
        self.skip(c.topic_id, &c.path, "used while this pass ran");
    }

    async fn taken_since_the_survey(&mut self, c: &Candidate) -> ServiceResult<bool> {
        let (proc_root, scratch, path) = (self.proc_root.to_path_buf(), self.scratch.clone(), c.path.clone());
        let holder = blocking(move || holders_of(&proc_root, &scratch, std::slice::from_ref(&path)).map(|mut h| h.held.remove(&path))).await?.map_err(in_use_error)?;
        if let Some(h) = holder {
            self.held_now(c, &h);
            return Ok(true);
        }
        if self.report.mode != Mode::Urgent && last_used(&c.path) != Some(c.last_use) {
            self.used_now(c);
            return Ok(true);
        }
        Ok(false)
    }

    async fn remove(&mut self, c: &Candidate, tier: Tier) -> ServiceResult<u64> {
        let bytes = self.size(c).await?;
        let dry_run = self.report.dry_run;
        if dry_run {
            let owned = c.path.clone();
            if let Some(reason) = blocking(move || repository_in(&owned, &[], None)).await? {
                self.skip(c.topic_id, &c.path, reason);
                return Ok(0);
            }
        } else {
            if self.taken_since_the_survey(c).await? {
                return Ok(0);
            }
            let (proc_root, scratch, owned) = (self.proc_root.to_path_buf(), self.scratch.clone(), c.path.clone());
            let used = (self.report.mode != Mode::Urgent).then_some(c.last_use);
            let work = scratch.join(c.topic_id.to_string()).join(crate::services::topic_files::WORK);
            match blocking(move || remove_build(&scratch, &work, &owned, used, |paths| holder_of_any(&proc_root, &scratch, paths))).await? {
                Ok(Removal::Removed) => {}
                Ok(Removal::Held(h)) => {
                    self.held_now(c, &h);
                    return Ok(0);
                }
                Ok(Removal::Used) => {
                    self.used_now(c);
                    return Ok(0);
                }
                Ok(Removal::Kept(reason)) => {
                    self.skip(c.topic_id, &c.path, reason);
                    return Ok(0);
                }
                Err(e) => {
                    self.fail(c.topic_id, &c.path, &e.to_string());
                    return Ok(0);
                }
            }
            self.memory.sizes.remove(&c.path);
            let path = c.path.to_string_lossy();
            let tier = if tier == Tier::Free { "free" } else { "soft" };
            tracing::info!(target: "applog", component = "low_disk", topic = c.topic_id, path = %path, tier, idle_h = self.idle(c).as_secs() / 3600, bytes, "build folder removed");
            tracing::info!(kind = scratch_sweep::KIND_TARGET, topic = c.topic_id, path = %path, bytes, "removed");
        }
        self.report.removed += 1;
        self.report.freed += bytes;
        let status = if dry_run { scratch_sweep::STATUS_PLANNED } else { scratch_sweep::STATUS_REMOVED };
        self.report.entries.push(SweepEntry {
            topic_id: c.topic_id,
            kind: scratch_sweep::KIND_TARGET.into(),
            path: c.path.to_string_lossy().into_owned(),
            bytes: i64::try_from(bytes).unwrap_or(i64::MAX),
            status: status.into(),
        });
        Ok(bytes)
    }

    async fn clear_leftovers(&mut self, leftovers: &[Candidate]) -> ServiceResult<()> {
        for c in leftovers {
            if matches!(c.hold, Hold::Process(_)) {
                self.keep(c);
            } else {
                self.remove(c, Tier::Free).await?;
            }
        }
        Ok(())
    }

    async fn held_since_the_survey(&self, c: &Candidate, limits: &Limits) -> ServiceResult<Option<Candidate>> {
        let live = (self.live)().await?.contains(&c.topic_id);
        let path = c.path.clone();
        let last_use = blocking(move || last_used(&path)).await?.unwrap_or(c.last_use);
        let hold = hold_of(None, live, SystemTime::now().duration_since(last_use).unwrap_or_default(), limits);
        Ok((hold != Hold::Free).then(|| Candidate { last_use, hold, ..c.clone() }))
    }

    async fn free_space(&mut self, cands: &[Candidate], limits: &Limits) -> ServiceResult<()> {
        let urgent = self.report.mode == Mode::Urgent;
        let needed = urgent || self.report.free_before < limits.start;
        let ordered = order(cands, urgent);
        let listed: HashSet<usize> = ordered.iter().map(|(i, _)| *i).collect();
        for (i, c) in cands.iter().enumerate() {
            if !listed.contains(&i) {
                self.keep(c);
            }
        }
        let mut queue: VecDeque<(usize, Tier)> = ordered.into();
        while let Some((i, tier)) = queue.pop_front() {
            let goal = if tier == Tier::Free { limits.stop } else { limits.urgent };
            if !needed || self.report.free_before.saturating_add(self.report.freed) >= goal {
                self.report.not_needed += 1;
                continue;
            }
            if tier == Tier::Free
                && !self.report.dry_run
                && let Some(now) = self.held_since_the_survey(&cands[i], limits).await?
            {
                if urgent {
                    let at = queue.iter().position(|(j, t)| *t == Tier::Soft && cands[*j].last_use > cands[i].last_use).unwrap_or(queue.len());
                    queue.insert(at, (i, Tier::Soft));
                } else {
                    self.keep(&now);
                }
                continue;
            }
            self.remove(&cands[i], tier).await?;
        }
        Ok(())
    }

    async fn fit_topics(&mut self, cands: &[Candidate], limits: &Limits) -> ServiceResult<()> {
        let topics: BTreeSet<i64> = cands.iter().map(|c| c.topic_id).collect();
        for topic_id in topics {
            let own: Vec<Candidate> = cands.iter().filter(|c| c.topic_id == topic_id).cloned().collect();
            let mut total = 0u64;
            for c in &own {
                total = total.saturating_add(self.size(c).await?);
            }
            if total <= limits.topic_max {
                continue;
            }
            for c in &own {
                self.keep(c);
            }
            for (i, tier) in order(&own, false) {
                if total <= limits.topic_max {
                    self.report.not_needed += 1;
                    continue;
                }
                if !self.report.dry_run && let Some(now) = self.held_since_the_survey(&own[i], limits).await? {
                    self.keep(&now);
                    continue;
                }
                total = total.saturating_sub(self.remove(&own[i], tier).await?);
            }
        }
        Ok(())
    }
}

async fn close_warnings(state: &AppState) -> ServiceResult<()> {
    for row in items_q::open_named_prefix(&state.pool, WARNING).await? {
        items_q::close(&state.pool, row.id, "disk space is back", false, By::Nier, now_ms()).await?;
        if let Some(row) = items_q::get(&state.pool, row.id).await? {
            items::publish(state, row).await?;
        }
    }
    Ok(())
}

async fn warn_person<L: Fn() -> F, F: Future<Output = ServiceResult<BTreeSet<i64>>>>(state: &AppState, pass: &mut Pass<'_, L>) -> ServiceResult<()> {
    for (c, h) in std::mem::take(&mut pass.blocked) {
        let topic_id = match topics_q::get_topic(&state.pool, c.topic_id).await? {
            Some(t) => t.id,
            None => topics::general(state).await?.id,
        };
        let name = format!("{WARNING}{}", c.path.display());
        if items_q::latest_named(&state.pool, topic_id, "later", &name).await?.is_some_and(|r| r.state == "open" || r.state == "selected") {
            continue;
        }
        let size = pass.size(&c).await?;
        let user = if h.pid == 0 { h.comm.clone() } else { format!("{} (pid {})", h.comm, h.pid) };
        let text = format!(
            "Disk almost full ({:.1} GB left): Nier did not delete {} ({:.1} GB) because {user} is using it. Stop that build or delete the folder.",
            pass.report.free_before.saturating_add(pass.report.freed) as f64 / GIB,
            c.path.strip_prefix(&pass.scratch).unwrap_or(&c.path).display(),
            size as f64 / GIB,
        );
        let n = NewItem { kind: "later".into(), short: items::short_of(&text), text, topic_id: Some(topic_id), name: Some(name), owner: Owner::Person, ..Default::default() };
        items::create(state, n).await?;
    }
    Ok(())
}

pub async fn pass_with<L, F>(state: &AppState, mode: Mode, limits: &Limits, dry_run: bool, memory: &mut Memory, live: L, proc_root: &Path) -> ServiceResult<LowDiskReport>
where
    L: Fn() -> F,
    F: Future<Output = ServiceResult<BTreeSet<i64>>>,
{
    let _lock = scratch_sweep::SWEEP_LOCK.lock().await;
    let free_before = free_of(state).await?;
    if !dry_run && free_before >= limits.urgent {
        close_warnings(state).await?;
    }
    let now = SystemTime::now();
    let scratch = state.config.scratch_dir.clone();
    let (at, root, busy, bounds) = (scratch.clone(), proc_root.to_path_buf(), live().await?, *limits);
    let found = blocking(move || survey(&at, &root, &busy, now, &bounds)).await?.map_err(in_use_error)?;
    let present: HashSet<&PathBuf> = found.cands.iter().map(|c| &c.path).collect();
    memory.sizes.retain(|path, _| present.contains(path));
    let report = LowDiskReport { mode, dry_run, free_before, freed: 0, removed: 0, not_needed: 0, kept_process: 0, kept_live: 0, kept_recent: 0, errors: 0, entries: Vec::new(), skipped: Vec::new() };
    let mut pass = Pass { live, proc_root, scratch, now, memory, report, blocked: Vec::new() };
    for (topic_id, path) in &found.unreadable {
        pass.skip(*topic_id, path, "cannot read");
    }
    pass.clear_leftovers(&found.leftovers).await?;
    if mode == Mode::Size {
        pass.fit_topics(&found.cands, limits).await?;
    } else {
        pass.free_space(&found.cands, limits).await?;
    }
    if !dry_run {
        warn_person(state, &mut pass).await?;
    }
    let r = pass.report;
    if mode != Mode::Size || r.removed + r.not_needed + r.skipped.len() > 0 {
        tracing::info!(
            target: "applog",
            component = "low_disk",
            mode = ?mode,
            dry_run,
            free_before = r.free_before,
            freed = r.freed,
            removed = r.removed,
            kept_process = r.kept_process,
            kept_live = r.kept_live,
            kept_recent = r.kept_recent,
            errors = r.errors,
            unreadable_processes = found.blind,
            "low-disk pass done"
        );
    }
    Ok(r)
}

pub async fn pass(state: &AppState, mode: Mode, limits: &Limits, dry_run: bool, memory: &mut Memory) -> ServiceResult<LowDiskReport> {
    pass_with(state, mode, limits, dry_run, memory, || live_topics(state), Path::new(PROC)).await
}

async fn tick(state: &AppState, memory: &mut Memory) -> ServiceResult<()> {
    if !state.config.scratch_dir.exists() {
        return Ok(());
    }
    let Some(mode) = due(free_of(state).await?, Instant::now(), memory, &Limits::PROD) else { return Ok(()) };
    match mode {
        Mode::Size => memory.last_size_check = Instant::now(),
        Mode::Low | Mode::Urgent => memory.last_pass = Some(Instant::now()),
    }
    pass(state, mode, &Limits::PROD, false, memory).await?;
    Ok(())
}

pub fn spawn(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut memory = Memory::new(Instant::now());
        let mut every = tokio::time::interval(disk::DISK_POLL);
        loop {
            every.tick().await;
            if let Err(e) = tick(&state, &mut memory).await {
                tracing::warn!(target: "applog", component = "low_disk", "low-disk tick failed");
                tracing::warn!(error = %e, "low-disk mode failed");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(name: &str, hours: u64, hold: Hold) -> Candidate {
        Candidate { topic_id: 1, path: PathBuf::from(name), last_use: SystemTime::UNIX_EPOCH + Duration::from_secs((1000 - hours) * 3600), hold }
    }

    fn holder() -> Hold {
        Hold::Process(Holder { pid: 1, comm: "cargo".into(), how: crate::services::proc_use::How::OpenFile })
    }

    fn names(cands: &[Candidate], urgent: bool) -> Vec<String> {
        order(cands, urgent).into_iter().map(|(i, _)| cands[i].path.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn the_oldest_free_folder_comes_first() {
        let cands = [cand("five_days", 120, Hold::Free), cand("two_hours", 2, Hold::Free), cand("nine_days", 216, Hold::Free)];
        assert_eq!(names(&cands, false), ["nine_days", "five_days", "two_hours"]);
    }

    #[test]
    fn a_folder_in_use_is_never_listed_when_not_urgent_even_when_it_is_the_oldest() {
        let cands = [cand("process", 900, holder()), cand("live", 800, Hold::LiveTopic), cand("recent", 700, Hold::Recent), cand("free", 2, Hold::Free)];
        assert_eq!(names(&cands, false), ["free"]);
    }

    #[test]
    fn urgent_takes_free_folders_first_then_soft_ones_and_never_a_process_held_one() {
        let cands = [cand("process", 900, holder()), cand("live", 800, Hold::LiveTopic), cand("recent", 700, Hold::Recent), cand("free_new", 2, Hold::Free), cand("free_old", 50, Hold::Free)];
        assert_eq!(names(&cands, true), ["free_old", "free_new", "live", "recent"]);
        assert_eq!(order(&cands, true).iter().map(|(_, t)| *t).collect::<Vec<_>>(), [Tier::Free, Tier::Free, Tier::Soft, Tier::Soft]);
    }

    #[test]
    fn a_pass_is_due_by_free_space_then_by_the_size_timer_with_both_gaps() {
        let limits = Limits::PROD;
        let start = Instant::now();
        let mut memory = Memory::new(start);
        let soon = start + Duration::from_secs(1);
        assert_eq!(due(limits.urgent - 1, soon, &memory, &limits), Some(Mode::Urgent));
        assert_eq!(due(limits.start - 1, soon, &memory, &limits), Some(Mode::Low));
        assert_eq!(due(limits.start, soon, &memory, &limits), None);
        memory.last_pass = Some(soon);
        assert_eq!(due(limits.urgent - 1, soon + URGENT_PASS_GAP - Duration::from_secs(1), &memory, &limits), None);
        assert_eq!(due(limits.urgent - 1, soon + URGENT_PASS_GAP, &memory, &limits), Some(Mode::Urgent));
        assert_eq!(due(limits.start - 1, soon + LOW_PASS_GAP - Duration::from_secs(1), &memory, &limits), None);
        assert_eq!(due(limits.start - 1, soon + LOW_PASS_GAP, &memory, &limits), Some(Mode::Low));
        assert_eq!(due(limits.start, start + SIZE_CHECK_EVERY, &memory, &limits), Some(Mode::Size));
    }
}
