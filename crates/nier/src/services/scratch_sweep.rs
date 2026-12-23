use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::proc_use::Holder;
use crate::services::scratch_scan::{Found, Kind, PROC, find, holders_of, newest_mtime, topic_dirs, tree_bytes};
use crate::services::topic_files;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use utoipa::ToSchema;

const WORKTREE_IDLE: Duration = Duration::from_secs(24 * 3600);
const TARGET_IDLE: Duration = Duration::from_secs(3 * 24 * 3600);
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) static SWEEP_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const IN_USE: &str = "in use:";
const MAIN_REFS: [&str; 3] = ["refs/remotes/origin/HEAD", "refs/remotes/origin/main", "refs/heads/main"];

pub const KIND_WORKTREE: &str = "worktree";
pub const KIND_TARGET: &str = "target";
pub const STATUS_PLANNED: &str = "planned";
pub const STATUS_REMOVED: &str = "removed";

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct SweepEntry {
    pub topic_id: i64,
    pub kind: String,
    pub path: String,
    pub bytes: i64,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct SweepSkip {
    pub topic_id: i64,
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SweepReport {
    pub dry_run: bool,
    pub worktrees: usize,
    pub targets: usize,
    pub bytes: i64,
    pub errors: usize,
    pub entries: Vec<SweepEntry>,
    pub skipped: Vec<SweepSkip>,
}

pub fn enabled_from(value: Option<&str>) -> bool {
    !value.is_some_and(|v| v.trim().eq_ignore_ascii_case("off"))
}

pub fn enabled() -> bool {
    enabled_from(std::env::var("NIER_SCRATCH_SWEEP").ok().as_deref())
}

pub fn is_idle(newest: SystemTime, now: SystemTime, min: Duration) -> bool {
    now.duration_since(newest).is_ok_and(|age| age >= min)
}

async fn git(dir: &Path, args: &[&str]) -> Result<(Option<i32>, String), String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C").arg(dir).args(args).kill_on_drop(true).stdin(std::process::Stdio::null()).env("GIT_TERMINAL_PROMPT", "0");
    let out = tokio::time::timeout(GIT_TIMEOUT, cmd.output()).await.map_err(|_| "git timed out".to_string())?.map_err(|e| e.to_string())?;
    Ok((out.status.code(), String::from_utf8_lossy(&out.stdout).trim().to_string()))
}

enum Verdict {
    Remove(PathBuf),
    Keep(&'static str),
}

async fn main_ref(main: &Path) -> Result<Option<&'static str>, String> {
    for candidate in MAIN_REFS {
        let spec = format!("{candidate}^{{commit}}");
        if git(main, &["rev-parse", "--verify", "--quiet", &spec]).await?.0 == Some(0) {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

async fn main_repo(wt: &Path) -> Result<PathBuf, String> {
    let (code, out) = git(wt, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).await?;
    if code != Some(0) || out.is_empty() {
        return Err("cannot find the main repository".into());
    }
    let common = PathBuf::from(out);
    if common.file_name().is_some_and(|n| n == ".git") {
        return common.parent().map(Path::to_path_buf).ok_or_else(|| "cannot find the main repository".to_string());
    }
    Ok(common)
}

async fn judge_worktree(wt: &Path, now: SystemTime) -> Result<Verdict, String> {
    let newest = newest_mtime(wt, 0).into_iter().chain(newest_mtime(&wt.join(".git"), 0)).max();
    if !newest.is_some_and(|t| is_idle(t, now, WORKTREE_IDLE)) {
        return Ok(Verdict::Keep("changed within 24 h"));
    }
    let (code, status) = git(wt, &["status", "--porcelain", "--untracked-files=normal"]).await?;
    if code != Some(0) {
        return Err("git status failed".into());
    }
    if !status.is_empty() {
        return Ok(Verdict::Keep("uncommitted changes"));
    }
    let main = main_repo(wt).await?;
    let Some(reference) = main_ref(&main).await? else { return Ok(Verdict::Keep("no main branch to compare with")) };
    match git(wt, &["merge-base", "--is-ancestor", "HEAD", reference]).await?.0 {
        Some(0) => Ok(Verdict::Remove(main)),
        Some(1) => Ok(Verdict::Keep("commits not merged into main")),
        _ => Err("merge check failed".into()),
    }
}

async fn remove_worktree(main: &Path, wt: &Path) -> Result<(), String> {
    let target = wt.to_string_lossy().into_owned();
    let (code, _) = git(main, &["worktree", "remove", "--force", &target]).await?;
    if code != Some(0) {
        return Err("git worktree remove failed".into());
    }
    git(main, &["worktree", "prune"]).await?;
    Ok(())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| e.to_string())
}

struct Sweep {
    scratch: PathBuf,
    dry_run: bool,
    now: SystemTime,
    held: HashMap<PathBuf, Holder>,
    report: SweepReport,
}

impl Sweep {
    fn skip(&mut self, topic_id: i64, dir: &Path, reason: &str) {
        self.report.skipped.push(SweepSkip { topic_id, path: dir.to_string_lossy().into_owned(), reason: reason.into() });
    }

    fn fail(&mut self, topic_id: i64, dir: &Path, e: &str) {
        self.report.errors += 1;
        self.skip(topic_id, dir, &format!("failed: {e}"));
    }

    fn took(&mut self, topic_id: i64, kind: &str, dir: &Path, bytes: i64, removed: bool) {
        if kind == KIND_WORKTREE {
            self.report.worktrees += 1;
        } else {
            self.report.targets += 1;
        }
        self.report.bytes += bytes;
        let status = if removed { STATUS_REMOVED } else { STATUS_PLANNED };
        self.report.entries.push(SweepEntry { topic_id, kind: kind.into(), path: dir.to_string_lossy().into_owned(), bytes, status: status.into() });
    }

    async fn taken_since_the_survey(&mut self, topic_id: i64, dir: &Path, used: Option<SystemTime>) -> bool {
        let (scratch, path) = (self.scratch.clone(), dir.to_path_buf());
        let now = blocking(move || holders_of(Path::new(PROC), &scratch, std::slice::from_ref(&path)).map(|mut h| (h.remove(&path), newest_mtime(&path, 2)))).await;
        match now {
            Ok(Ok((Some(h), _))) => self.skip(topic_id, dir, &h.reason()),
            Ok(Ok((None, at))) if used.is_some() && at != used => self.skip(topic_id, dir, "used while this sweep ran"),
            Ok(Ok(_)) => return false,
            Ok(Err(e)) => self.fail(topic_id, dir, &format!("cannot tell what is in use: {e}")),
            Err(e) => self.fail(topic_id, dir, &e),
        }
        true
    }

    async fn topic(&mut self, topic_id: i64, found: &[Found]) {
        let mut worktrees: Vec<&Found> = found.iter().filter(|f| f.kind == Kind::Worktree).collect();
        worktrees.sort_by(|a, b| b.depth.cmp(&a.depth).then_with(|| a.path.cmp(&b.path)));
        let mut gone: Vec<&Path> = Vec::new();
        for wt in worktrees {
            if gone.iter().any(|g| wt.path.starts_with(g)) {
                continue;
            }
            if self.worktree(topic_id, &wt.path).await {
                gone.push(&wt.path);
            }
        }
        for t in found.iter().filter(|f| f.kind == Kind::Target) {
            if gone.iter().any(|g| t.path.starts_with(g)) {
                continue;
            }
            self.target(topic_id, &t.path).await;
        }
    }

    async fn target(&mut self, topic_id: i64, dir: &Path) {
        let newest = newest_mtime(dir, 2);
        if !newest.is_some_and(|t| is_idle(t, self.now, TARGET_IDLE)) {
            return self.skip(topic_id, dir, "build folder used within 3 days");
        }
        if let Some(reason) = self.held.get(dir).map(Holder::reason) {
            return self.skip(topic_id, dir, &reason);
        }
        let owned = dir.to_path_buf();
        let Ok(bytes) = blocking(move || tree_bytes(&owned)).await else { return self.fail(topic_id, dir, "size walk failed") };
        if !self.dry_run {
            if self.taken_since_the_survey(topic_id, dir, newest).await {
                return;
            }
            let owned = dir.to_path_buf();
            match blocking(move || std::fs::remove_dir_all(owned)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return self.fail(topic_id, dir, &e.to_string()),
                Err(e) => return self.fail(topic_id, dir, &e),
            }
        }
        self.took(topic_id, KIND_TARGET, dir, bytes, !self.dry_run);
    }

    async fn worktree(&mut self, topic_id: i64, dir: &Path) -> bool {
        if let Some(reason) = self.held.get(dir).map(Holder::reason) {
            self.skip(topic_id, dir, &reason);
            return false;
        }
        let main = match judge_worktree(dir, self.now).await {
            Ok(Verdict::Remove(main)) => main,
            Ok(Verdict::Keep(reason)) => {
                self.skip(topic_id, dir, reason);
                return false;
            }
            Err(e) => {
                self.fail(topic_id, dir, &e);
                return false;
            }
        };
        let owned = dir.to_path_buf();
        let Ok(bytes) = blocking(move || tree_bytes(&owned)).await else {
            self.fail(topic_id, dir, "size walk failed");
            return false;
        };
        if !self.dry_run {
            if self.taken_since_the_survey(topic_id, dir, None).await {
                return false;
            }
            if let Err(e) = remove_worktree(&main, dir).await {
                self.fail(topic_id, dir, &e);
                return false;
            }
        }
        self.took(topic_id, KIND_WORKTREE, dir, bytes, !self.dry_run);
        true
    }
}

type Survey = (Vec<(i64, Vec<Found>)>, HashMap<PathBuf, Holder>);

fn survey(scratch: &Path) -> std::io::Result<Survey> {
    let topics: Vec<(i64, Vec<Found>)> = topic_dirs(scratch).into_iter().map(|(id, dir)| (id, find(&dir.join(topic_files::WORK)))).collect();
    let paths: Vec<PathBuf> = topics.iter().flat_map(|(_, found)| found.iter().map(|f| f.path.clone())).collect();
    let held = if paths.is_empty() { HashMap::new() } else { holders_of(Path::new(PROC), scratch, &paths)? };
    Ok((topics, held))
}

pub async fn run(state: &AppState, dry_run: bool) -> ServiceResult<SweepReport> {
    let _lock = SWEEP_LOCK.lock().await;
    let report = SweepReport { dry_run, worktrees: 0, targets: 0, bytes: 0, errors: 0, entries: Vec::new(), skipped: Vec::new() };
    let scratch = state.config.scratch_dir.clone();
    let at = scratch.clone();
    let (topics, held) = blocking(move || survey(&at))
        .await
        .map_err(ServiceError::Internal)?
        .map_err(|e| ServiceError::Internal(format!("cannot tell what is in use: {e}")))?;
    let mut sweep = Sweep { scratch, dry_run, now: SystemTime::now(), held, report };
    for (id, found) in &topics {
        sweep.topic(*id, found).await;
    }
    let r = &sweep.report;
    let kept_in_use = r.skipped.iter().filter(|s| s.reason.starts_with(IN_USE)).count();
    tracing::info!(target: "applog", component = "scratch_sweep", dry_run, worktrees = r.worktrees, targets = r.targets, bytes = r.bytes, errors = r.errors, skipped = r.skipped.len(), kept_in_use, "scratch sweep done");
    Ok(sweep.report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_needs_the_full_minimum_age() {
        let now = SystemTime::now();
        assert!(is_idle(now - Duration::from_secs(25 * 3600), now, WORKTREE_IDLE));
        assert!(!is_idle(now - Duration::from_secs(23 * 3600), now, WORKTREE_IDLE));
        assert!(!is_idle(now + Duration::from_secs(60), now, WORKTREE_IDLE));
    }

    #[test]
    fn only_off_disables_the_sweep() {
        assert!(enabled_from(None));
        assert!(enabled_from(Some("on")));
        assert!(enabled_from(Some("")));
        assert!(!enabled_from(Some("off")));
        assert!(!enabled_from(Some(" OFF ")));
    }
}
