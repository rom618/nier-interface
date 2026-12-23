use crate::AppState;
use crate::db::items::{self as items_q, ItemRow, NewItem, Owner};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::proc_use::Holder;
use crate::services::items::{self, ItemAnswer, ItemResult, ItemView};
use crate::services::scratch_scan::{Found, Kind, PROC, checkout, find, holders_of, newest_mtime, topic_dirs, tree_bytes};
use crate::services::{topic_files, topics};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use utoipa::ToSchema;

const WORKTREE_IDLE: Duration = Duration::from_secs(24 * 3600);
const TARGET_IDLE: Duration = Duration::from_secs(3 * 24 * 3600);
const ASK_AFTER: Duration = Duration::from_secs(21 * 24 * 3600);
pub const ASK_OPEN_MAX: usize = 10;
const QUESTION: &str = "worktree:";
const VERB: &str = "scratch-worktree";
const CHANGED_SINCE: &str = "not removed: the worktree changed since the question";
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) static SWEEP_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const IN_USE: &str = "in use:";
const MAIN_REFS: [&str; 3] = ["refs/remotes/origin/HEAD", "refs/remotes/origin/main", "refs/heads/main"];

pub const KIND_WORKTREE: &str = "worktree";
pub const KIND_TARGET: &str = "target";
pub const STATUS_PLANNED: &str = "planned";
pub const STATUS_REMOVED: &str = "removed";
pub const STATUS_ASKED: &str = "asked";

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
    pub asked: usize,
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
    Unmerged(Unmerged),
}

struct Unmerged {
    main: PathBuf,
    reference: &'static str,
    dirty: bool,
    activity: SystemTime,
}

struct Old {
    topic_id: i64,
    path: PathBuf,
    state: Unmerged,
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

async fn git_out(dir: &Path, args: &[&str]) -> Result<String, String> {
    let (code, out) = git(dir, args).await?;
    if code != Some(0) {
        return Err(format!("git {} failed", args.join(" ")));
    }
    Ok(out)
}

fn worktree_mtime(wt: &Path) -> Option<SystemTime> {
    let dot_git = wt.join(".git");
    let mut paths = vec![wt.to_path_buf(), dot_git.clone()];
    if let Some(gitdir) = std::fs::read_to_string(&dot_git).ok().and_then(|t| Some(wt.join(t.strip_prefix("gitdir:")?.trim()))) {
        paths.extend(["HEAD", "logs/HEAD", "index"].map(|f| gitdir.join(f)));
    }
    paths.iter().filter_map(|p| newest_mtime(p, 0)).max()
}

async fn is_dirty(wt: &Path) -> Result<bool, String> {
    Ok(!git_out(wt, &["--no-optional-locks", "status", "--porcelain", "--untracked-files=normal"]).await?.is_empty())
}

async fn judge_worktree(wt: &Path, now: SystemTime) -> Result<Verdict, String> {
    let touched = worktree_mtime(wt);
    if !touched.is_some_and(|t| is_idle(t, now, WORKTREE_IDLE)) {
        return Ok(Verdict::Keep("changed within 24 h"));
    }
    let committed = git_out(wt, &["log", "-1", "--format=%ct", "HEAD"]).await?.parse().map_err(|_| "cannot read the last commit date".to_string())?;
    let Some(activity) = touched.max(Some(UNIX_EPOCH + Duration::from_secs(committed))) else { return Err("cannot date the worktree".into()) };
    if !is_idle(activity, now, WORKTREE_IDLE) {
        return Ok(Verdict::Keep("changed within 24 h"));
    }
    let dirty = is_dirty(wt).await?;
    let main = main_repo(wt).await?;
    let Some(reference) = main_ref(&main).await? else { return Ok(Verdict::Keep(if dirty { "uncommitted changes" } else { "no main branch to compare with" })) };
    match git(wt, &["merge-base", "--is-ancestor", "HEAD", reference]).await?.0 {
        Some(0) if !dirty => Ok(Verdict::Remove(main)),
        Some(0 | 1) => Ok(Verdict::Unmerged(Unmerged { main, reference, dirty, activity })),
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
    old: Vec<Old>,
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

    fn asked(&mut self, topic_id: i64, dir: &Path) {
        self.report.asked += 1;
        self.report.entries.push(SweepEntry { topic_id, kind: KIND_WORKTREE.into(), path: dir.to_string_lossy().into_owned(), bytes: 0, status: STATUS_ASKED.into() });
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
            if found.iter().any(|o| o.kind == Kind::Worktree && o.path != wt.path && o.path.starts_with(&wt.path) && !gone.contains(&o.path.as_path())) {
                self.skip(topic_id, &wt.path, "holds another worktree");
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
            Ok(Verdict::Unmerged(state)) => {
                if is_idle(state.activity, self.now, ASK_AFTER) {
                    self.old.push(Old { topic_id, path: dir.to_path_buf(), state });
                } else {
                    self.skip(topic_id, dir, if state.dirty { "uncommitted changes" } else { "commits not merged into main" });
                }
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

fn asked_before(row: &ItemRow) -> Option<String> {
    if row.state == "open" || row.state == "selected" {
        Some(format!("waiting for your answer (item #{})", row.id))
    } else if row.closed_line.as_deref() == Some(CHANGED_SINCE) {
        None
    } else if row.choice.as_deref() == Some("keep") {
        Some(format!("kept by you (item #{})", row.id))
    } else {
        Some(format!("already asked (item #{})", row.id))
    }
}

async fn ask(state: &AppState, sweep: &mut Sweep, old: &Old, open: &mut usize, open_max: usize) -> ServiceResult<Result<(), String>> {
    let wt = old.path.as_path();
    let facts = async {
        let head = git_out(wt, &["rev-parse", "HEAD"]).await?;
        let branch = git_out(wt, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
        let ahead: u64 = git_out(wt, &["rev-list", "--count", &format!("{}..HEAD", old.state.reference)]).await?.parse().map_err(|_| "cannot count the commits".to_string())?;
        let on_a_ref = branch != "HEAD" || !git_out(wt, &["for-each-ref", "--count=1", "--contains", "HEAD", "refs/heads", "refs/remotes"]).await?.is_empty();
        let canonical = wt.canonicalize().map_err(|e| e.to_string())?;
        Ok::<_, String>((head, branch, ahead, on_a_ref, canonical))
    };
    let (head, branch, ahead, on_a_ref, canonical) = match facts.await {
        Ok(f) => f,
        Err(e) => return Ok(Err(e)),
    };
    let name = format!("{QUESTION}{}@{head}", canonical.display());
    let existing = topics_q::get_topic(&state.pool, old.topic_id).await?;
    let lookup = match &existing {
        Some(t) => Some(t.id),
        None => topics_q::general_topic(&state.pool).await?.map(|t| t.id),
    };
    if let Some(topic_id) = lookup
        && let Some(reason) = items_q::latest_named(&state.pool, topic_id, "decision", &name).await?.as_ref().and_then(asked_before)
    {
        sweep.skip(old.topic_id, wt, &reason);
        return Ok(Ok(()));
    }
    if *open >= open_max {
        sweep.skip(old.topic_id, wt, &format!("not asked yet: {open} questions already open"));
        return Ok(Ok(()));
    }
    *open += 1;
    if sweep.dry_run {
        sweep.skip(old.topic_id, wt, "would ask you");
        return Ok(Ok(()));
    }
    let topic_id = match existing {
        Some(t) => t.id,
        None => topics::general(state).await?.id,
    };
    let work = sweep.scratch.join(old.topic_id.to_string()).join(topic_files::WORK);
    let date = time::OffsetDateTime::from(old.state.activity).date();
    let commits = if ahead == 1 { "commit" } else { "commits" };
    let mut text = format!(
        "Old worktree not merged: {} ({}, {ahead} {commits} not in main, last change {date}). Remove it? {}",
        wt.strip_prefix(&work).unwrap_or(wt).display(),
        if branch == "HEAD" { "no branch".to_string() } else { format!("branch {branch}") },
        match (on_a_ref, branch == "HEAD") {
            (false, _) => "Its commits are on no branch: git would delete them after a while.",
            (true, true) => "Its commits stay in the repository.",
            (true, false) => "The branch and its commits stay in the repository.",
        }
    );
    if old.state.dirty {
        text.push_str(" Its uncommitted changes would be lost.");
    }
    let body = json!({"verb": VERB, "path": canonical, "repo": old.state.main, "head": head, "branch": branch, "dirty": old.state.dirty});
    let choices = json!([{"id": "remove", "label": "Remove"}, {"id": "keep", "label": "Keep"}]);
    let n = NewItem {
        kind: "decision".into(),
        short: items::short_of(&text),
        text,
        topic_id: Some(topic_id),
        name: Some(name),
        body: Some(body.to_string()),
        choices_json: Some(choices.to_string()),
        owner: Owner::Person,
        ..Default::default()
    };
    items::create(state, n).await?;
    sweep.asked(old.topic_id, wt);
    Ok(Ok(()))
}

type Survey = (Vec<(i64, Vec<Found>)>, HashMap<PathBuf, Holder>);

fn survey(scratch: &Path) -> std::io::Result<Survey> {
    let topics: Vec<(i64, Vec<Found>)> = topic_dirs(scratch).into_iter().map(|(id, dir)| (id, find(&dir.join(topic_files::WORK)))).collect();
    let paths: Vec<PathBuf> = topics.iter().flat_map(|(_, found)| found.iter().map(|f| f.path.clone())).collect();
    let held = if paths.is_empty() { HashMap::new() } else { holders_of(Path::new(PROC), scratch, &paths)? };
    Ok((topics, held))
}

pub async fn run(state: &AppState, dry_run: bool) -> ServiceResult<SweepReport> {
    run_with(state, dry_run, ASK_OPEN_MAX).await
}

pub async fn run_with(state: &AppState, dry_run: bool, ask_open_max: usize) -> ServiceResult<SweepReport> {
    let _lock = SWEEP_LOCK.lock().await;
    let report = SweepReport { dry_run, worktrees: 0, targets: 0, asked: 0, bytes: 0, errors: 0, entries: Vec::new(), skipped: Vec::new() };
    let scratch = state.config.scratch_dir.clone();
    let at = scratch.clone();
    let (topics, held) = blocking(move || survey(&at))
        .await
        .map_err(ServiceError::Internal)?
        .map_err(|e| ServiceError::Internal(format!("cannot tell what is in use: {e}")))?;
    let mut sweep = Sweep { scratch, dry_run, now: SystemTime::now(), held, old: Vec::new(), report };
    for (id, found) in &topics {
        sweep.topic(*id, found).await;
    }
    let mut old = std::mem::take(&mut sweep.old);
    old.sort_by(|a, b| a.state.activity.cmp(&b.state.activity).then_with(|| a.path.cmp(&b.path)));
    let mut open = items_q::open_named_prefix(&state.pool, QUESTION).await?.len();
    for o in &old {
        if let Err(e) = ask(state, &mut sweep, o, &mut open, ask_open_max).await? {
            sweep.fail(o.topic_id, &o.path, &e);
        }
    }
    let r = &sweep.report;
    let kept_in_use = r.skipped.iter().filter(|s| s.reason.starts_with(IN_USE)).count();
    tracing::info!(target: "applog", component = "scratch_sweep", dry_run, worktrees = r.worktrees, targets = r.targets, asked = r.asked, bytes = r.bytes, errors = r.errors, skipped = r.skipped.len(), kept_in_use, "scratch sweep done");
    Ok(sweep.report)
}

#[derive(serde::Deserialize)]
struct Question {
    verb: String,
    path: PathBuf,
    head: String,
    branch: String,
    dirty: bool,
}

fn question_of(item: &ItemRow) -> Option<Question> {
    if item.kind != "decision" {
        return None;
    }
    let q: Question = serde_json::from_str(item.body.as_deref()?).ok()?;
    (q.verb == VERB).then_some(q)
}

fn is_swept_worktree(scratch: &Path, path: &Path) -> bool {
    topic_dirs(scratch).into_iter().flat_map(|(_, dir)| find(&dir.join(topic_files::WORK))).any(|f| f.kind == Kind::Worktree && f.path.canonicalize().is_ok_and(|p| p == path))
}

async fn remove_asked(state: &AppState, q: &Question) -> ServiceResult<(&'static str, Option<String>)> {
    let internal = ServiceError::Internal;
    let (scratch, path) = (state.config.scratch_dir.clone(), q.path.clone());
    let still_there = blocking(move || is_swept_worktree(&scratch, &path)).await.map_err(internal)?;
    if !still_there {
        return Ok(("already gone", None));
    }
    let head = git_out(&q.path, &["rev-parse", "HEAD"]).await.map_err(internal)?;
    if head != q.head || (!q.dirty && is_dirty(&q.path).await.map_err(internal)?) {
        return Ok((CHANGED_SINCE, None));
    }
    let (scratch, path) = (state.config.scratch_dir.clone(), q.path.clone());
    let holder = blocking(move || holders_of(Path::new(PROC), &scratch, std::slice::from_ref(&path)).map(|mut h| h.remove(&path)))
        .await
        .map_err(internal)?
        .map_err(|e| internal(format!("cannot tell what is in use: {e}")))?;
    if let Some(h) = holder {
        return Err(ServiceError::Conflict(format!("an agent is using this worktree right now ({} pid {}); try again later", h.comm, h.pid)));
    }
    if let Some(inner) = inner_worktree(&q.path) {
        return Err(ServiceError::Conflict(format!("this worktree holds another one ({}); remove that one first", inner.display())));
    }
    let main = main_repo(&q.path).await.map_err(internal)?;
    remove_worktree(&main, &q.path).await.map_err(internal)?;
    let summary = if q.branch == "HEAD" { format!("removed; it was at commit {}", q.head) } else { format!("removed; branch {} kept", q.branch) };
    Ok(("remove", Some(summary)))
}

fn inner_worktree(wt: &Path) -> Option<PathBuf> {
    let mut out = Vec::new();
    checkout(wt, 0, &mut out);
    out.into_iter().find(|f| f.kind == Kind::Worktree).map(|f| f.path)
}

pub async fn answer_if_worktree(state: &AppState, id: i64, a: &ItemAnswer) -> ServiceResult<Option<ItemView>> {
    let Some(item) = items_q::get(&state.pool, id).await? else { return Ok(None) };
    let Some(question) = question_of(&item) else { return Ok(None) };
    if item.state != "open" {
        return Err(ServiceError::Conflict("item is not open; undo it first".into()));
    }
    let (choice, line, result) = match a.choice.as_deref() {
        Some("keep") => ("keep", "kept".to_string(), "null".to_string()),
        Some("remove") => match remove_asked(state, &question).await? {
            ("remove", Some(summary)) => {
                let result = ItemResult { summary: summary.clone(), name: None, topic_id: None, thread_id: None, created: false };
                ("remove", summary, serde_json::to_string(&result).map_err(|e| ServiceError::Internal(e.to_string()))?)
            }
            (why, _) => ("remove", why.to_string(), "null".to_string()),
        },
        _ => return Err(ServiceError::BadRequest("choice must be remove or keep".into())),
    };
    if !items_q::close_answered(&state.pool, id, choice, &line, &result, now_ms()).await? {
        return Err(ServiceError::Conflict("item is not open".into()));
    }
    let row = items_q::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    Ok(Some(items::publish(state, row).await?))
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
