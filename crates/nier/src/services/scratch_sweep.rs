use crate::AppState;
use crate::db::items::{self as items_q, ItemRow, NewItem, Owner};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::proc_use::{Holder, Holders};
use crate::services::items::{self, ItemAnswer, ItemResult, ItemView};
use crate::services::scratch_remove::{Removal, holder_of_any, remove_build};
use crate::services::scratch_scan::{Found, Kind, PROC, checkout, find, holders_of, last_used, repository_in, topic_dirs, tree_bytes};
use crate::services::scratch_worktree::{Loss, Unmerged, Verdict, git_out, holds_other_work, is_idle, judge_worktree, loss_of, main_repo, remove_answered, remove_merged, stores_submodules};
use crate::services::{topic_files, topics};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use utoipa::ToSchema;

const TARGET_IDLE: Duration = Duration::from_secs(3 * 24 * 3600);
const ASK_AFTER: Duration = Duration::from_secs(21 * 24 * 3600);
pub const ASK_OPEN_MAX: usize = 10;
const QUESTION: &str = "worktree:";
const VERB: &str = "scratch-worktree";
const CHANGED_SINCE: &str = "not removed: the worktree changed since the question";
const NAMED_MAX: usize = 10;
pub(crate) static SWEEP_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const IN_USE: &str = "in use:";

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

struct Old {
    topic_id: i64,
    path: PathBuf,
    state: Unmerged,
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
        tracing::warn!(topic = topic_id, path = %dir.display(), error = %e, "scratch folder kept: it could not be checked");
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
        if removed {
            log_removal(topic_id, kind, dir, bytes);
        }
        let status = if removed { STATUS_REMOVED } else { STATUS_PLANNED };
        self.report.entries.push(SweepEntry { topic_id, kind: kind.into(), path: dir.to_string_lossy().into_owned(), bytes, status: status.into() });
    }

    async fn taken_since_the_survey(&mut self, topic_id: i64, dir: &Path, used: Option<SystemTime>) -> bool {
        let (scratch, path) = (self.scratch.clone(), dir.to_path_buf());
        let now = blocking(move || holders_of(Path::new(PROC), &scratch, std::slice::from_ref(&path)).map(|mut h| (h.held.remove(&path), last_used(&path)))).await;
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
        let mut gone: Vec<PathBuf> = Vec::new();
        for wt in worktrees {
            if gone.iter().any(|g| wt.path.starts_with(g)) {
                continue;
            }
            if found.iter().any(|o| o.kind == Kind::Worktree && o.path != wt.path && o.path.starts_with(&wt.path) && !gone.contains(&o.path)) {
                self.skip(topic_id, &wt.path, "holds another worktree");
                continue;
            }
            if self.worktree(topic_id, &wt.path, &gone).await {
                gone.push(wt.path.clone());
            }
        }
        for t in found.iter().filter(|f| matches!(f.kind, Kind::Target | Kind::Leftover)) {
            if gone.iter().any(|g| t.path.starts_with(g)) {
                continue;
            }
            self.target(topic_id, &t.path, t.kind == Kind::Leftover).await;
        }
    }

    async fn target(&mut self, topic_id: i64, dir: &Path, leftover: bool) {
        let newest = last_used(dir);
        if !leftover && !newest.is_some_and(|t| is_idle(t, self.now, TARGET_IDLE)) {
            return self.skip(topic_id, dir, "build folder used within 3 days");
        }
        if let Some(reason) = self.held.get(dir).map(Holder::reason) {
            return self.skip(topic_id, dir, &reason);
        }
        let owned = dir.to_path_buf();
        let Ok(bytes) = blocking(move || tree_bytes(&owned)).await else { return self.fail(topic_id, dir, "size walk failed") };
        if self.dry_run {
            let owned = dir.to_path_buf();
            match blocking(move || repository_in(&owned, &[], None)).await {
                Ok(None) => {}
                Ok(Some(reason)) => return self.skip(topic_id, dir, reason),
                Err(e) => return self.fail(topic_id, dir, &e),
            }
        } else {
            if self.taken_since_the_survey(topic_id, dir, newest).await {
                return;
            }
            let (scratch, owned) = (self.scratch.clone(), dir.to_path_buf());
            let work = scratch.join(topic_id.to_string()).join(topic_files::WORK);
            match blocking(move || remove_build(&scratch, &work, &owned, newest, |paths| holder_of_any(Path::new(PROC), &scratch, paths))).await {
                Ok(Ok(Removal::Removed)) => {}
                Ok(Ok(Removal::Held(h))) => return self.skip(topic_id, dir, &h.reason()),
                Ok(Ok(Removal::Used)) => return self.skip(topic_id, dir, "used while this sweep ran"),
                Ok(Ok(Removal::Kept(reason))) => return self.skip(topic_id, dir, reason),
                Ok(Err(e)) => return self.fail(topic_id, dir, &e.to_string()),
                Err(e) => return self.fail(topic_id, dir, &e),
            }
        }
        self.took(topic_id, KIND_TARGET, dir, bytes, !self.dry_run);
    }

    async fn shares(&mut self, topic_id: i64, dir: &Path, gone: &[PathBuf]) -> bool {
        match holds_other_work(dir, gone).await {
            Ok(None) => return false,
            Ok(Some(reason)) => self.skip(topic_id, dir, &reason),
            Err(e) => self.fail(topic_id, dir, &e),
        }
        true
    }

    async fn worktree(&mut self, topic_id: i64, dir: &Path, gone: &[PathBuf]) -> bool {
        if let Some(reason) = self.held.get(dir).map(Holder::reason) {
            self.skip(topic_id, dir, &reason);
            return false;
        }
        match judge_worktree(dir, self.now).await {
            Ok(Verdict::Remove(_)) => {}
            Ok(Verdict::Keep(reason)) => {
                self.skip(topic_id, dir, reason);
                return false;
            }
            Ok(Verdict::Unmerged(state)) => {
                if is_idle(state.activity, self.now, ASK_AFTER) {
                    if self.shares(topic_id, dir, gone).await {
                        return false;
                    }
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
        }
        if self.shares(topic_id, dir, gone).await {
            return false;
        }
        let owned = dir.to_path_buf();
        let Ok(bytes) = blocking(move || tree_bytes(&owned)).await else {
            self.fail(topic_id, dir, "size walk failed");
            return false;
        };
        if !self.dry_run {
            let (scratch, path) = (self.scratch.clone(), dir.to_path_buf());
            let in_use = async move { Ok(holder_in(scratch, path).await?.map(|h| h.reason())) };
            let work = self.scratch.join(topic_id.to_string()).join(topic_files::WORK);
            match remove_merged(dir, &work, gone, self.now, in_use).await {
                Ok(None) => {}
                Ok(Some(reason)) => {
                    self.skip(topic_id, dir, &reason);
                    return false;
                }
                Err(e) => {
                    self.fail(topic_id, dir, &e);
                    return false;
                }
            }
        }
        self.took(topic_id, KIND_WORKTREE, dir, bytes, !self.dry_run);
        true
    }
}

async fn holder_in(scratch: PathBuf, path: PathBuf) -> Result<Option<Holder>, String> {
    let found = blocking(move || holders_of(Path::new(PROC), &scratch, std::slice::from_ref(&path)).map(|mut h| h.held.remove(&path))).await?;
    found.map_err(|e| format!("cannot tell what is in use: {e}"))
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

fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn log_removal(topic_id: i64, kind: &str, dir: &Path, bytes: i64) {
    let path = dir.to_string_lossy();
    let what = if kind == KIND_WORKTREE { "worktree removed" } else { "build folder removed" };
    tracing::info!(target: "applog", component = "scratch_sweep", topic = topic_id, path = %path, bytes, "{what}");
    tracing::info!(kind, topic = topic_id, path = %path, bytes, "removed");
}

fn named(all: &[String], separator: &str) -> String {
    let mut named: Vec<String> = all.iter().take(NAMED_MAX).cloned().collect();
    if all.len() > NAMED_MAX {
        named.push(format!("and {} more", all.len() - NAMED_MAX));
    }
    named.join(separator)
}

fn what_is_lost(loss: &Loss, unpushed: usize) -> String {
    let mut lost = vec![counted(loss.uncommitted, "uncommitted file")];
    if !loss.ignored.is_empty() {
        lost.push(format!("the ignored {}", named(&loss.ignored, ", ")));
    }
    lost.extend(loss.operations.iter().map(|operation| format!("an unfinished {operation}")));
    if !loss.refs.is_empty() {
        lost.push(format!("the refs only this worktree has, {}", named(&loss.refs, ", ")));
    }
    if !loss.hidden.is_empty() {
        lost.push(format!("the changes git hides in {}", named(&loss.hidden, ", ")));
    }
    if !loss.commits.is_empty() {
        lost.push(format!("{} on no branch ({})", counted(loss.commits.len(), "commit"), named(&loss.commits, "; ")));
    }
    let last = lost.pop().unwrap_or_default();
    let lost = if lost.is_empty() { last } else { format!("{} and {last}", lost.join(", ")) };
    let kept = match (loss.branch == "HEAD", unpushed) {
        (true, _) => "Its commits stay in the repository.".to_string(),
        (false, 0) => "The branch stays in the repository.".to_string(),
        (false, n) => format!("The branch stays in the repository with its {}.", counted(n, "unpushed commit")),
    };
    if loss.commits.is_empty() {
        return format!("Removing it would lose {lost}. {kept}");
    }
    let them = if loss.commits.len() == 1 { "it" } else { "them" };
    let after = if loss.branch == "HEAD" { String::new() } else { format!(" {kept}") };
    format!("Removing it would lose {lost}; git would delete {them} after a while.{after}")
}

async fn count_commits(wt: &Path, args: &[&str]) -> Result<usize, String> {
    git_out(wt, &[&["rev-list", "--count"], args].concat()).await?.parse().map_err(|_| "cannot count the commits".to_string())
}

async fn ask(state: &AppState, sweep: &mut Sweep, old: &Old, open: &mut usize, open_max: usize) -> ServiceResult<Result<(), String>> {
    let wt = old.path.as_path();
    let facts = async {
        let loss = loss_of(wt).await?;
        let range = format!("{}..HEAD", old.state.reference);
        let ahead = count_commits(wt, &[&range]).await?;
        let unpushed = count_commits(wt, &[&range, "--not", "--remotes"]).await?;
        let canonical = crate::platform::dirs::canonical(wt).map_err(|e| e.to_string())?;
        Ok::<_, String>((loss, ahead, unpushed, canonical))
    };
    let (loss, ahead, unpushed, canonical) = match facts.await {
        Ok(f) => f,
        Err(e) => return Ok(Err(e)),
    };
    let head = &loss.head;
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
    let text = format!(
        "Old worktree not merged: {} ({}, {} not in main, {unpushed} not pushed, last change {date}). Remove it? {}",
        wt.strip_prefix(&work).unwrap_or(wt).display(),
        if loss.branch == "HEAD" { "no branch".to_string() } else { format!("branch {}", loss.branch) },
        counted(ahead, "commit"),
        what_is_lost(&loss, unpushed)
    );
    let body = json!({"verb": VERB, "path": canonical, "repo": old.state.main, "head": loss.head, "branch": loss.branch, "fingerprint": loss.fingerprint});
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

type Survey = (Vec<(i64, Vec<Found>)>, Holders);

fn survey(scratch: &Path) -> std::io::Result<Survey> {
    let topics: Vec<(i64, Vec<Found>)> = topic_dirs(scratch).into_iter().map(|(id, dir)| (id, find(&dir.join(topic_files::WORK)))).collect();
    let paths: Vec<PathBuf> = topics.iter().flat_map(|(_, found)| found.iter().map(|f| f.path.clone())).collect();
    let held = if paths.is_empty() { Holders::default() } else { holders_of(Path::new(PROC), scratch, &paths)? };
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
    let (topics, Holders { held, unreadable }) = blocking(move || survey(&at))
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
    tracing::info!(target: "applog", component = "scratch_sweep", dry_run, worktrees = r.worktrees, targets = r.targets, asked = r.asked, bytes = r.bytes, errors = r.errors, skipped = r.skipped.len(), kept_in_use, unreadable_processes = unreadable, "scratch sweep done");
    Ok(sweep.report)
}

#[derive(serde::Deserialize)]
struct Question {
    verb: String,
    path: PathBuf,
    head: String,
    branch: String,
    fingerprint: String,
}

fn question_of(item: &ItemRow) -> Option<Question> {
    if item.kind != "decision" {
        return None;
    }
    let q: Question = serde_json::from_str(item.body.as_deref()?).ok()?;
    (q.verb == VERB).then_some(q)
}

fn is_swept_worktree(scratch: &Path, path: &Path) -> bool {
    topic_dirs(scratch).into_iter().flat_map(|(_, dir)| find(&dir.join(topic_files::WORK))).any(|f| f.kind == Kind::Worktree && crate::platform::dirs::canonical(&f.path).is_ok_and(|p| p == path))
}

async fn remove_asked(state: &AppState, q: &Question) -> ServiceResult<(&'static str, Option<String>)> {
    let _lock = SWEEP_LOCK.lock().await;
    let internal = ServiceError::Internal;
    let (scratch, path) = (state.config.scratch_dir.clone(), q.path.clone());
    let still_there = blocking(move || is_swept_worktree(&scratch, &path)).await.map_err(internal)?;
    if !still_there {
        return Ok(("already gone", None));
    }
    if let Some(inner) = inner_worktree(&q.path) {
        return Err(ServiceError::Conflict(format!("this worktree holds another one ({}); remove that one first", inner.display())));
    }
    if let Some(why) = holds_other_work(&q.path, &[]).await.map_err(internal)? {
        return Err(ServiceError::Conflict(format!("this worktree {why}; move or remove it first")));
    }
    let main = main_repo(&q.path).await.map_err(internal)?;
    let (scratch, path) = (state.config.scratch_dir.clone(), q.path.clone());
    let (topic_id, bytes) = blocking(move || (topic_of(&scratch, &path), tree_bytes(&path))).await.map_err(internal)?;
    let topic_id = topic_id.ok_or_else(|| internal("not in a topic folder".into()))?;
    let now = loss_of(&q.path).await.map_err(internal)?;
    if now.head != q.head || now.fingerprint != q.fingerprint {
        return Ok((CHANGED_SINCE, None));
    }
    if stores_submodules(&q.path).await.map_err(internal)? {
        return Err(ServiceError::Conflict("this worktree holds a submodule stored in its git folder; move or remove it first".into()));
    }
    if let Some(h) = holder_in(state.config.scratch_dir.clone(), q.path.clone()).await.map_err(internal)? {
        return Err(ServiceError::Conflict(format!("an agent is using this worktree right now ({}); try again later", h.who())));
    }
    let work = state.config.scratch_dir.join(topic_id.to_string()).join(topic_files::WORK);
    remove_answered(&main, &q.path, &work).await.map_err(internal)?;
    log_removal(topic_id, KIND_WORKTREE, &q.path, bytes);
    let summary = if q.branch == "HEAD" { format!("removed; it was at commit {}", q.head) } else { format!("removed; branch {} kept", q.branch) };
    Ok(("remove", Some(summary)))
}

fn topic_of(scratch: &Path, path: &Path) -> Option<i64> {
    topic_dirs(scratch).into_iter().find_map(|(id, dir)| path.starts_with(crate::platform::dirs::canonical(&dir).ok()?).then_some(id))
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
    let (state, choice) = (state.clone(), a.choice.clone());
    // Its own task: closing the page must not stop git partway.
    let settled = tokio::spawn(async move { settle(&state, id, &question, choice.as_deref()).await });
    settled.await.map_err(|e| ServiceError::Internal(e.to_string()))?.map(Some)
}

async fn settle(state: &AppState, id: i64, question: &Question, answer: Option<&str>) -> ServiceResult<ItemView> {
    let (choice, line, result) = match answer {
        Some("keep") => ("keep", "kept".to_string(), "null".to_string()),
        Some("remove") => match remove_asked(state, question).await? {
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
    items::publish(state, row).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_off_disables_the_sweep() {
        assert!(enabled_from(None));
        assert!(enabled_from(Some("on")));
        assert!(enabled_from(Some("")));
        assert!(!enabled_from(Some("off")));
        assert!(!enabled_from(Some(" OFF ")));
    }
}
