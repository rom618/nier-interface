use crate::platform::{dirs, files};
#[cfg(windows)]
use crate::services::{proc_use, scratch_remove::aside_in};
use crate::services::scratch_scan::{WALK_CAP, is_target, newest_mtime, repository_in};
use crate::util::time::unix_parts;
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const WORKTREE_IDLE: Duration = Duration::from_secs(24 * 3600);
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const REMOVE_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const REBUILDABLE: [&str; 7] = ["node_modules", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache", ".turbo", ".phpunit.result.cache"];
const OPERATIONS: [(&str, &str); 7] = [("rebase-merge", "rebase"), ("rebase-apply", "rebase"), ("MERGE_HEAD", "merge"), ("CHERRY_PICK_HEAD", "cherry-pick"), ("REVERT_HEAD", "revert"), ("BISECT_LOG", "bisect"), ("sequencer", "sequence of cherry-picks or reverts")];
const PRIVATE_REFS: [&str; 3] = ["refs/worktree", "refs/bisect", "refs/rewritten"];
const MAIN_REFS: [&str; 3] = ["refs/remotes/origin/HEAD", "refs/remotes/origin/main", "refs/heads/main"];
const GIT_OPTIONS: &[&str] = if cfg!(windows) { &["-c", "core.longpaths=true"] } else { &[] };

pub fn is_idle(newest: SystemTime, now: SystemTime, min: Duration) -> bool {
    now.duration_since(newest).is_ok_and(|age| age >= min)
}

async fn git_raw(dir: &Path, args: &[&str]) -> Result<(Option<i32>, Vec<u8>), String> {
    git_within(GIT_TIMEOUT, dir, args).await
}

async fn git_within(limit: Duration, dir: &Path, args: &[&str]) -> Result<(Option<i32>, Vec<u8>), String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C").arg(dir).args(GIT_OPTIONS).args(args).kill_on_drop(true).stdin(std::process::Stdio::null()).env("GIT_TERMINAL_PROMPT", "0");
    let out = tokio::time::timeout(limit, cmd.output()).await.map_err(|_| "git timed out".to_string())?.map_err(|e| e.to_string())?;
    Ok((out.status.code(), out.stdout))
}

pub(crate) async fn git(dir: &Path, args: &[&str]) -> Result<(Option<i32>, String), String> {
    let (code, out) = git_raw(dir, args).await?;
    Ok((code, String::from_utf8_lossy(&out).trim().to_string()))
}

async fn git_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let (code, out) = git_raw(dir, args).await?;
    if code != Some(0) {
        return Err(format!("git {} failed", args.join(" ")));
    }
    Ok(out)
}

pub(crate) enum Verdict {
    Remove(PathBuf),
    Keep(&'static str),
    Unmerged(Unmerged),
}

pub(crate) struct Unmerged {
    pub main: PathBuf,
    pub reference: &'static str,
    pub dirty: bool,
    pub activity: SystemTime,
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

pub(crate) async fn main_repo(wt: &Path) -> Result<PathBuf, String> {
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

pub(crate) async fn git_out(dir: &Path, args: &[&str]) -> Result<String, String> {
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

/// A name that cannot be read is an error: the folder that holds it is then kept.
fn git_path(name: &[u8]) -> Result<PathBuf, String> {
    files::os_str(name).map(|n| PathBuf::from(&*n)).map_err(|e| format!("unreadable file name from git: {e}"))
}

fn newest_listed(wt: &Path, listed: &[u8]) -> Result<Option<SystemTime>, String> {
    let mut newest = None;
    for name in listed.split(|b| *b == 0).filter(|f| !f.is_empty()) {
        let file = wt.join(git_path(name)?);
        newest = newest.max(file.ancestors().find_map(|p| newest_mtime(p, 0)));
    }
    Ok(newest)
}

async fn last_change(wt: &Path) -> Result<SystemTime, String> {
    let at = |seconds: &str| seconds.parse().map(|s| UNIX_EPOCH + Duration::from_secs(s)).map_err(|_| "cannot read a date of the history".to_string());
    let committed = at(&git_out(wt, &["log", "-1", "--format=%ct", "HEAD"]).await?)?;
    let moved = git_out(wt, &["log", "-g", "-1", "--format=%gd", "--date=unix", "HEAD"]).await?;
    let moved = match moved.split_once("@{") {
        Some((_, rest)) => Some(at(rest.trim_end_matches('}'))?),
        None => None,
    };
    let listed = git_bytes(wt, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"]).await?;
    let owned = wt.to_path_buf();
    let written = tokio::task::spawn_blocking(move || newest_listed(&owned, &listed)).await.map_err(|e| e.to_string())??;
    Ok([moved, written].into_iter().flatten().fold(committed, SystemTime::max))
}

async fn git_dir(wt: &Path) -> Result<PathBuf, String> {
    git_out(wt, &["rev-parse", "--path-format=absolute", "--git-dir"]).await.map(PathBuf::from)
}

/// A checkout made by `git worktree add`: its git folder is `<common>/worktrees/<name>`.
async fn is_linked(wt: &Path) -> Result<bool, String> {
    let common = git_out(wt, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).await?;
    let real = |p: &Path| dirs::canonical(p).map_err(|e| e.to_string());
    Ok(real(&git_dir(wt).await?)?.parent() == Some(real(Path::new(&common))?.join("worktrees").as_path()))
}

pub(crate) async fn judge_worktree(wt: &Path, now: SystemTime) -> Result<Verdict, String> {
    let touched = worktree_mtime(wt);
    if !touched.is_some_and(|t| is_idle(t, now, WORKTREE_IDLE)) {
        return Ok(Verdict::Keep("changed within 24 h"));
    }
    if !is_linked(wt).await? {
        return Ok(Verdict::Keep("not a linked worktree"));
    }
    let changed = last_change(wt).await?;
    let activity = touched.map_or(changed, |t| t.max(changed));
    if !is_idle(activity, now, WORKTREE_IDLE) {
        return Ok(Verdict::Keep("changed within 24 h"));
    }
    let dirty = is_dirty(wt).await?;
    let main = main_repo(wt).await?;
    let Some(reference) = main_ref(&main).await? else { return Ok(Verdict::Keep(if dirty { "uncommitted changes" } else { "no main branch to compare with" })) };
    match git(wt, &["merge-base", "--is-ancestor", "HEAD", reference]).await?.0 {
        Some(0 | 1) if stores_submodules(wt).await? => Ok(Verdict::Keep("holds a submodule stored in its git folder")),
        Some(0) if !dirty => Ok(only_here(wt).await?.kept_for().map_or(Verdict::Remove(main), Verdict::Keep)),
        Some(0 | 1) => Ok(Verdict::Unmerged(Unmerged { main, reference, dirty, activity })),
        _ => Err("merge check failed".into()),
    }
}

#[cfg(unix)]
async fn remove_worktree(main: &Path, wt: &Path, _: &Path, force: bool) -> Result<(), String> {
    let target = wt.to_string_lossy().into_owned();
    let mut args = vec!["worktree", "remove", target.as_str()];
    if force {
        args.push("--force");
    }
    if git_within(REMOVE_TIMEOUT, main, &args).await?.0 != Some(0) {
        return Err("git worktree remove failed".into());
    }
    Ok(())
}

#[cfg(windows)]
async fn move_worktree(main: &Path, from: &Path, to: &Path) -> Result<(), String> {
    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
    if git_within(REMOVE_TIMEOUT, main, &["worktree", "move", &from, &to]).await?.0 != Some(0) {
        return Err("git could not move the worktree; a file in it may be open".into());
    }
    Ok(())
}

/// Windows deletes no open file, so git would stop with half a work tree. The folder is first moved
/// aside, which fails as a whole while anything in it is open; the next sweep finishes a deletion that stops.
#[cfg(windows)]
async fn remove_worktree(main: &Path, wt: &Path, work: &Path, force: bool) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let entry = git_dir(wt).await?;
    if entry.parent().and_then(Path::file_name).is_none_or(|n| n != "worktrees") {
        return Err("not a linked worktree".into());
    }
    let aside = aside_in(work).map_err(text)?;
    move_worktree(main, wt, &aside).await?;
    // Windows moves the folder of a running program: asked again, now that no path leads to it.
    let looked = aside.clone();
    let held = tokio::task::spawn_blocking(move || proc_use::holders(Path::new(""), Path::new(""), std::slice::from_ref(&looked)).map(|h| h.held.into_values().next())).await;
    let mut reason = match held {
        Ok(Ok(holder)) => holder.map(|h| h.reason()),
        Ok(Err(e)) => Some(e.to_string()),
        Err(e) => Some(e.to_string()),
    };
    if reason.is_none() && !force && is_dirty(&aside).await.unwrap_or(true) {
        reason = Some("changed while this sweep ran".into());
    }
    if let Some(reason) = reason {
        move_worktree(main, &aside, wt).await.map_err(|e| format!("{reason}; left at {}: {e}", aside.display()))?;
        return Err(reason);
    }
    std::fs::remove_file(aside.join(".git")).map_err(text)?;
    std::fs::remove_dir_all(entry).map_err(text)?;
    std::fs::remove_dir_all(&aside).map_err(text)
}

/// Removes a worktree the person agreed to lose.
pub(crate) async fn remove_answered(main: &Path, wt: &Path, work: &Path) -> Result<(), String> {
    remove_worktree(main, wt, work, true).await
}

/// Removes a merged worktree if every reason to keep it is still absent, `in_use` asked last; else says which one appeared.
pub(crate) async fn remove_merged(wt: &Path, work: &Path, gone: &[PathBuf], now: SystemTime, in_use: impl Future<Output = Result<Option<String>, String>>) -> Result<Option<String>, String> {
    let main = match judge_worktree(wt, now).await? {
        Verdict::Remove(main) => main,
        Verdict::Keep(reason) => return Ok(Some(reason.into())),
        Verdict::Unmerged(_) => return Ok(Some("changed while this sweep ran".into())),
    };
    if let Some(reason) = holds_other_work(wt, gone).await? {
        return Ok(Some(reason));
    }
    if let Some(reason) = in_use.await? {
        return Ok(Some(reason));
    }
    remove_worktree(&main, wt, work, false).await?;
    Ok(None)
}

fn status_entries(raw: &[u8]) -> Result<Vec<([u8; 2], PathBuf)>, String> {
    let mut fields = raw.split(|b| *b == 0);
    let mut out = Vec::new();
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        let code = [field[0], field[1]];
        if code.iter().any(|c| matches!(c, b'R' | b'C')) {
            fields.next();
        }
        out.push((code, git_path(&field[3..])?));
    }
    Ok(out)
}

/// Why removing this worktree would take other work with it; `gone` are folders this run already removed.
pub(crate) async fn holds_other_work(wt: &Path, gone: &[PathBuf]) -> Result<Option<String>, String> {
    if git_dir(wt).await?.join("locked").try_exists().map_err(|e| e.to_string())? {
        return Ok(Some("is locked (git worktree lock)".into()));
    }
    let real = dirs::canonical(wt).map_err(|e| e.to_string())?;
    let gone: Vec<PathBuf> = gone.iter().filter_map(|g| dirs::canonical(g).ok()).collect();
    let listed = git_bytes(wt, &["worktree", "list", "--porcelain", "-z"]).await?;
    for field in listed.split(|b| *b == 0) {
        let Some(path) = field.strip_prefix(b"worktree ") else { continue };
        let path = git_path(path)?;
        let path = dirs::canonical(&path).unwrap_or(path);
        if path != real && path.starts_with(&real) && !gone.contains(&path) {
            return Ok(Some("holds another worktree".into()));
        }
    }
    let store = submodule_store(wt).await?;
    let found = tokio::task::spawn_blocking(move || repository_in(&real, &gone, Some(&store))).await.map_err(|e| e.to_string())?;
    Ok(found.map(str::to_string))
}

async fn submodule_store(wt: &Path) -> Result<PathBuf, String> {
    let gitdir = git_dir(wt).await?;
    Ok(dirs::canonical(&gitdir).map_err(|e| e.to_string())?.join("modules"))
}

/// A submodule of a linked worktree keeps its commits in that worktree's git folder; true when in doubt.
pub(crate) async fn stores_submodules(wt: &Path) -> Result<bool, String> {
    let store = submodule_store(wt).await?;
    Ok(std::fs::read_dir(store).map_or_else(|e| e.kind() != ErrorKind::NotFound, |mut entries| entries.next().is_some()))
}

fn rebuildable(wt: &Path, listed: &Path) -> bool {
    let full = wt.join(listed);
    let compiled = listed.extension().is_some_and(|e| e == "pyc") && !full.symlink_metadata().is_ok_and(|m| m.is_dir());
    compiled || listed.iter().any(|part| REBUILDABLE.iter().any(|name| part == *name)) || full.ancestors().take_while(|a| *a != wt).any(is_target)
}

/// What a worktree and its git folder hold that goes with them.
struct OnlyHere {
    changed: Vec<([u8; 2], PathBuf)>,
    ignored: Vec<PathBuf>,
    commits: Vec<String>,
    operations: Vec<&'static str>,
    refs: Vec<(String, String)>,
    hidden: Vec<PathBuf>,
}

impl OnlyHere {
    fn kept_for(&self) -> Option<&'static str> {
        let reasons = [
            (!self.ignored.is_empty(), "ignored files"),
            (!self.commits.is_empty(), "commits only this worktree remembers"),
            (!self.operations.is_empty(), "an unfinished git operation"),
            (!self.refs.is_empty(), "refs private to this worktree"),
            (!self.hidden.is_empty(), "changes git hides"),
        ];
        reasons.into_iter().find_map(|(found, reason)| found.then_some(reason))
    }
}

async fn only_here(wt: &Path) -> Result<OnlyHere, String> {
    let status = git_bytes(wt, &["--no-optional-locks", "status", "--porcelain", "-z", "--untracked-files=all", "--ignored=matching"]).await?;
    let (ignored, changed): (Vec<_>, Vec<_>) = status_entries(&status)?.into_iter().partition(|(code, _)| code == b"!!");
    let owned = wt.to_path_buf();
    let ignored = tokio::task::spawn_blocking(move || ignored.into_iter().map(|(_, p)| p).filter(|p| !rebuildable(&owned, p)).collect());
    let ignored = ignored.await.map_err(|e| e.to_string())?;
    let reflog = git_out(wt, &["log", "-g", "--format=%H", "HEAD"]).await?;
    let mut tips: Vec<&str> = reflog.lines().chain(["HEAD"]).collect();
    tips.sort_unstable();
    tips.dedup();
    let commits = git_out(wt, &[&["log", "--format=%h %s"][..], &tips, &["--not", "--branches", "--remotes", "--tags"]].concat()).await?;
    let gitdir = git_dir(wt).await?;
    let mut operations = Vec::new();
    for (file, operation) in OPERATIONS {
        if gitdir.join(file).try_exists().map_err(|e| e.to_string())? && !operations.contains(&operation) {
            operations.push(operation);
        }
    }
    let listed = git_out(wt, &[&["for-each-ref", "--format=%(refname) %(objectname)"][..], &PRIVATE_REFS].concat()).await?;
    let refs = listed.lines().filter_map(|l| l.split_once(' ')).map(|(name, at)| (name.to_string(), at.to_string())).collect();
    let flagged = git_bytes(wt, &["ls-files", "-v", "-z"]).await?;
    let hidden = flagged.split(|b| *b == 0).filter(|f| f.len() > 2 && (f[0] == b'S' || f[0].is_ascii_lowercase()));
    let hidden = hidden.map(|f| git_path(&f[2..])).collect::<Result<_, _>>()?;
    Ok(OnlyHere { changed, ignored, commits: commits.lines().map(str::to_string).collect(), operations, refs, hidden })
}

pub(crate) struct Loss {
    pub head: String,
    pub branch: String,
    pub uncommitted: usize,
    pub ignored: Vec<String>,
    pub commits: Vec<String>,
    pub operations: Vec<&'static str>,
    pub refs: Vec<String>,
    pub hidden: Vec<String>,
    pub fingerprint: String,
}

/// Every file under the ignored entries; an error when there are too many to tell whether one changed.
fn files_below(entries: Vec<PathBuf>) -> Result<Vec<PathBuf>, String> {
    let mut stack = entries;
    let mut files = Vec::new();
    while let Some(at) = stack.pop() {
        if !at.symlink_metadata().map_err(|e| e.to_string())?.is_dir() {
            files.push(at);
            continue;
        }
        for entry in std::fs::read_dir(&at).map_err(|e| e.to_string())? {
            stack.push(entry.map_err(|e| e.to_string())?.path());
            if stack.len() + files.len() >= WALK_CAP {
                return Err("too many ignored files to check".into());
            }
        }
    }
    files.sort();
    Ok(files)
}

fn hash_of(parts: &[String], files: &[PathBuf]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
        hash.update([0]);
    }
    for file in files {
        let stat = file.symlink_metadata().and_then(|m| Ok((m.len(), unix_parts(m.modified()?)))).map(|(len, (secs, nanos))| format!("{len} {secs} {nanos}")).unwrap_or_else(|_| "gone".into());
        hash.update(file.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(stat);
        hash.update([0]);
    }
    hex::encode(hash.finalize())
}

/// What removing this worktree would lose, and a fingerprint that changes whenever that does.
pub(crate) async fn loss_of(wt: &Path) -> Result<Loss, String> {
    // Windows spells a folder several ways (short names): the fingerprint names its files by one.
    let wt = &if cfg!(windows) { dirs::canonical(wt).map_err(|e| e.to_string())? } else { wt.to_path_buf() };
    let head = git_out(wt, &["rev-parse", "HEAD"]).await?;
    let branch = git_out(wt, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    let OnlyHere { changed, ignored, commits, operations, refs, hidden } = only_here(wt).await?;
    let uncommitted = changed.len();
    let mut parts = vec![head.clone(), branch.clone(), commits.join("\n"), operations.join(" ")];
    parts.extend(refs.iter().map(|(name, at)| format!("{name} {at}")));
    parts.extend(changed.iter().map(|(code, p)| format!("{} {}", String::from_utf8_lossy(code), p.display())));
    let lossy = |paths: &[PathBuf]| paths.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
    let (named_ignored, named_hidden) = (lossy(&ignored), lossy(&hidden));
    let owned = wt.to_path_buf();
    let hashed = tokio::task::spawn_blocking(move || {
        let mut files: Vec<PathBuf> = changed.iter().map(|(_, p)| p).chain(&hidden).map(|p| owned.join(p)).collect();
        files.extend(files_below(ignored.iter().map(|p| owned.join(p)).collect())?);
        Ok::<_, String>(hash_of(&parts, &files))
    });
    let fingerprint = hashed.await.map_err(|e| e.to_string())??;
    let refs = refs.into_iter().map(|(name, _)| name).collect();
    Ok(Loss { head, branch, uncommitted, ignored: named_ignored, commits, operations, refs, hidden: named_hidden, fingerprint })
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

    fn run_git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?} {}", String::from_utf8_lossy(&out.stderr));
    }

    #[tokio::test]
    async fn a_reason_to_keep_that_appeared_since_the_verdict_stops_the_removal() {
        let dir = tempfile::tempdir().unwrap();
        let (main, wt) = (dir.path().join("main"), dir.path().join("wt"));
        std::fs::create_dir_all(&main).unwrap();
        run_git(&main, &["init", "-q", "-b", "main"]);
        std::fs::write(main.join(".gitignore"), ".env\n").unwrap();
        run_git(&main, &["add", ".gitignore"]);
        run_git(&main, &["commit", "-q", "-m", "init"]);
        run_git(&main, &["worktree", "add", "-q", "-b", "done", wt.to_str().unwrap()]);
        let later = SystemTime::now() + 2 * WORKTREE_IDLE;
        assert!(matches!(judge_worktree(&wt, later).await, Ok(Verdict::Remove(_))));
        std::fs::write(wt.join(".env"), "KEY=1\n").unwrap();
        assert_eq!(remove_merged(&wt, dir.path(), &[], later, async { Ok(None) }).await, Ok(Some("ignored files".into())));
        assert!(wt.join(".env").exists());
        std::fs::remove_file(wt.join(".env")).unwrap();
        assert_eq!(remove_merged(&wt, dir.path(), &[], later, async { Ok(Some("in use".into())) }).await, Ok(Some("in use".into())));
        assert!(remove_merged(&wt, dir.path(), &[], later, async { Err("no /proc".into()) }).await.is_err() && wt.exists());
        #[cfg(windows)]
        {
            let mut late = None;
            let opened = async {
                late = Some(std::fs::File::open(wt.join(".gitignore")).map_err(|e| e.to_string())?);
                Ok(None)
            };
            assert!(remove_merged(&wt, dir.path(), &[], later, opened).await.is_err());
            assert!(wt.join(".gitignore").exists() && wt.join(".git").exists());
        }
        assert_eq!(remove_merged(&wt, dir.path(), &[], later, async { Ok(None) }).await, Ok(None));
        assert!(!wt.exists());
    }

    #[test]
    fn a_renamed_entry_takes_its_two_paths() {
        let got = status_entries(b"R  new\0a\0?? dir/\0!! target/\0");
        assert_eq!(got.unwrap(), vec![(*b"R ", PathBuf::from("new")), (*b"??", PathBuf::from("dir/")), (*b"!!", PathBuf::from("target/"))]);
    }
}
