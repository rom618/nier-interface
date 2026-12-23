use crate::AppState;
use crate::error::{ServiceError, ServiceResult};
use crate::services::proc_use::{self, Holder};
use crate::services::topic_files;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use utoipa::ToSchema;

const WORKTREE_IDLE: Duration = Duration::from_secs(24 * 3600);
const TARGET_IDLE: Duration = Duration::from_secs(3 * 24 * 3600);
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const WALK_CAP: usize = 1_000_000;
const SCAN_DEPTH: u8 = 3;
const RUSTC_INFO: &str = ".rustc_info.json";
const CACHEDIR_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
pub(crate) const PROC: &str = "/proc";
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

pub fn is_cache_tag(content: &[u8]) -> bool {
    content.starts_with(CACHEDIR_SIGNATURE)
}

pub fn is_idle(newest: SystemTime, now: SystemTime, min: Duration) -> bool {
    now.duration_since(newest).is_ok_and(|age| age >= min)
}

pub(crate) fn newest_mtime(path: &Path, depth: u8) -> Option<SystemTime> {
    let meta = path.symlink_metadata().ok()?;
    let mut newest = meta.modified().ok()?;
    if depth > 0 && meta.is_dir() {
        for child in std::fs::read_dir(path).ok()?.flatten() {
            if let Some(t) = newest_mtime(&child.path(), depth - 1) {
                newest = newest.max(t);
            }
        }
    }
    Some(newest)
}

pub(crate) fn tree_bytes(root: &Path) -> i64 {
    use std::os::unix::fs::MetadataExt;
    let mut stack = vec![root.to_path_buf()];
    let mut linked: HashSet<(u64, u64)> = HashSet::new();
    let mut seen = 0usize;
    let mut total = 0u64;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            seen += 1;
            if seen >= WALK_CAP {
                return i64::try_from(total).unwrap_or(i64::MAX);
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.nlink() <= 1 || linked.insert((meta.dev(), meta.ino())) {
                total += meta.blocks() * 512;
            }
        }
    }
    i64::try_from(total).unwrap_or(i64::MAX)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Target,
    Worktree,
    Plain,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    pub kind: Kind,
    pub path: PathBuf,
    pub depth: u8,
}

fn classify(dir: &Path) -> Kind {
    if let Ok(head) = read_head(&dir.join("CACHEDIR.TAG")) {
        if is_cache_tag(&head) {
            return Kind::Target;
        }
    }
    if dir.join(RUSTC_INFO).symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Kind::Target;
    }
    let git = dir.join(".git");
    if git.symlink_metadata().is_ok_and(|m| m.is_file()) && read_head(&git).is_ok_and(|h| h.starts_with(b"gitdir:")) {
        return Kind::Worktree;
    }
    Kind::Plain
}

fn has_git_dir(dir: &Path) -> bool {
    dir.join(".git").symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn visible_subdirs(dir: &Path) -> Vec<PathBuf> {
    subdirs(dir)
        .into_iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n != "node_modules" && !n.starts_with('.')))
        .collect()
}

fn claude_worktrees(dir: &Path, depth: u8, out: &mut Vec<Found>) {
    for child in subdirs(&dir.join(".claude/worktrees")) {
        match classify(&child) {
            Kind::Target => out.push(Found { kind: Kind::Target, path: child, depth: depth + 1 }),
            Kind::Worktree => {
                out.push(Found { kind: Kind::Worktree, path: child.clone(), depth: depth + 1 });
                checkout(&child, depth + 1, out);
            }
            Kind::Plain => {}
        }
    }
}

fn checkout(dir: &Path, depth: u8, out: &mut Vec<Found>) {
    for child in visible_subdirs(dir) {
        match classify(&child) {
            Kind::Target => out.push(Found { kind: Kind::Target, path: child, depth: depth + 1 }),
            Kind::Worktree => {
                out.push(Found { kind: Kind::Worktree, path: child.clone(), depth: depth + 1 });
                checkout(&child, depth + 1, out);
            }
            Kind::Plain => {}
        }
    }
    claude_worktrees(dir, depth, out);
}

fn scan(dir: &Path, depth: u8, out: &mut Vec<Found>) {
    for child in visible_subdirs(dir) {
        let d = depth + 1;
        match classify(&child) {
            Kind::Target => out.push(Found { kind: Kind::Target, path: child, depth: d }),
            Kind::Worktree => {
                out.push(Found { kind: Kind::Worktree, path: child.clone(), depth: d });
                checkout(&child, d, out);
            }
            Kind::Plain if has_git_dir(&child) => checkout(&child, d, out),
            Kind::Plain if d <= SCAN_DEPTH => scan(&child, d, out),
            Kind::Plain => {}
        }
    }
    claude_worktrees(dir, depth, out);
}

pub(crate) fn find(work: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    scan(work, 0, &mut out);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn read_head(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)?.take(64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    out.sort();
    out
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

pub(crate) fn holders_of(proc_root: &Path, scratch: &Path, paths: &[PathBuf]) -> std::io::Result<HashMap<PathBuf, Holder>> {
    let scratch = scratch.canonicalize()?;
    let real: Vec<(&PathBuf, PathBuf)> = paths.iter().filter_map(|p| Some((p, p.canonicalize().ok()?))).collect();
    let canonical: Vec<PathBuf> = real.iter().map(|(_, c)| c.clone()).collect();
    let scope = if canonical.iter().all(|c| c.starts_with(&scratch)) { scratch.as_path() } else { Path::new("/") };
    let held = proc_use::holders(proc_root, scope, &canonical)?;
    Ok(real.into_iter().filter_map(|(p, c)| Some((p.clone(), held.get(&c)?.clone()))).collect())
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

pub(crate) fn topic_dirs(scratch: &Path) -> Vec<(i64, PathBuf)> {
    let mut out: Vec<(i64, PathBuf)> = subdirs(scratch).into_iter().filter_map(|p| Some((p.file_name()?.to_str()?.parse().ok()?, p))).collect();
    out.sort();
    out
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
    fn the_cargo_cache_tag_signature_is_recognised() {
        assert!(is_cache_tag(b"Signature: 8a477f597d28d172789f06886806bc55\n# comment"));
        assert!(!is_cache_tag(b"Signature: 00000000000000000000000000000000"));
        assert!(!is_cache_tag(b""));
    }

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

    #[test]
    fn classify_tells_targets_worktrees_and_plain_folders_apart() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("t");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\n").unwrap();
        let w = d.path().join("w");
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join(".git"), "gitdir: /x/.git/worktrees/w\n").unwrap();
        let g = d.path().join("g");
        std::fs::create_dir_all(g.join(".git")).unwrap();
        let p = d.path().join("p");
        std::fs::create_dir_all(&p).unwrap();
        assert_eq!((classify(&t), classify(&w), classify(&g), classify(&p)), (Kind::Target, Kind::Worktree, Kind::Plain, Kind::Plain));
    }

    fn mk_target(dir: &Path) {
        std::fs::create_dir_all(dir.join("debug")).unwrap();
        std::fs::write(dir.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\n").unwrap();
    }

    fn mk_worktree(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(".git"), "gitdir: /x/.git/worktrees/w\n").unwrap();
    }

    fn found(work: &Path) -> Vec<(Kind, String, u8)> {
        find(work).into_iter().map(|f| (f.kind, f.path.strip_prefix(work).unwrap().to_string_lossy().into_owned(), f.depth)).collect()
    }

    #[test]
    fn a_rustc_info_file_without_a_tag_makes_a_target() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("target-shared");
        std::fs::create_dir_all(t.join("debug")).unwrap();
        std::fs::write(t.join(".rustc_info.json"), "{}").unwrap();
        assert_eq!(classify(&t), Kind::Target);
        let odd_dir = d.path().join("odd");
        std::fs::create_dir_all(odd_dir.join(".rustc_info.json")).unwrap();
        assert_eq!(classify(&odd_dir), Kind::Plain);
    }

    #[test]
    fn find_reaches_claude_worktrees_and_their_targets_but_not_source_trees() {
        let d = tempfile::tempdir().unwrap();
        let w = d.path();
        std::fs::create_dir_all(w.join("repo/.git")).unwrap();
        mk_worktree(&w.join("repo/.claude/worktrees/a"));
        mk_target(&w.join("repo/.claude/worktrees/a/target"));
        mk_target(&w.join("repo/target"));
        mk_target(&w.join("repo/src/deep/target"));
        mk_target(&w.join("a/b/c/target"));
        mk_target(&w.join("a/b/c/d/target"));
        mk_target(&w.join("x/node_modules/t"));
        mk_target(&w.join(".hidden/t"));
        mk_target(&w.join("y/.cache/t"));
        std::fs::create_dir_all(w.join("repo/target/debug/deps/inner")).unwrap();
        let got = found(w);
        assert_eq!(
            got,
            vec![
                (Kind::Target, "a/b/c/target".to_string(), 4),
                (Kind::Worktree, "repo/.claude/worktrees/a".to_string(), 2),
                (Kind::Target, "repo/.claude/worktrees/a/target".to_string(), 3),
                (Kind::Target, "repo/target".to_string(), 2),
            ]
        );
    }

    #[test]
    fn tree_bytes_counts_allocated_blocks_and_a_hard_link_once() {
        use std::os::unix::fs::MetadataExt;
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.bin"), vec![1u8; 4096]).unwrap();
        let blocks = d.path().join("a.bin").metadata().unwrap().blocks() as i64 * 512;
        assert_eq!(tree_bytes(d.path()), blocks);
        std::fs::hard_link(d.path().join("a.bin"), d.path().join("b.bin")).unwrap();
        assert_eq!(tree_bytes(d.path()), blocks);
        std::fs::write(d.path().join("c.bin"), vec![2u8; 4096]).unwrap();
        assert_eq!(tree_bytes(d.path()), 2 * blocks);
    }
}
