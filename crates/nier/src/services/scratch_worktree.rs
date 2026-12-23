use crate::services::scratch_scan::{WALK_CAP, newest_mtime};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const WORKTREE_IDLE: Duration = Duration::from_secs(24 * 3600);
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const MAIN_REFS: [&str; 3] = ["refs/remotes/origin/HEAD", "refs/remotes/origin/main", "refs/heads/main"];

pub fn is_idle(newest: SystemTime, now: SystemTime, min: Duration) -> bool {
    now.duration_since(newest).is_ok_and(|age| age >= min)
}

async fn git_raw(dir: &Path, args: &[&str]) -> Result<(Option<i32>, Vec<u8>), String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C").arg(dir).args(args).kill_on_drop(true).stdin(std::process::Stdio::null()).env("GIT_TERMINAL_PROMPT", "0");
    let out = tokio::time::timeout(GIT_TIMEOUT, cmd.output()).await.map_err(|_| "git timed out".to_string())?.map_err(|e| e.to_string())?;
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

fn newest_listed(wt: &Path, listed: &[u8]) -> Option<SystemTime> {
    let files = listed.split(|b| *b == 0).filter(|f| !f.is_empty()).map(|f| wt.join(OsStr::from_bytes(f)));
    files.filter_map(|file| file.ancestors().find_map(|p| newest_mtime(p, 0))).max()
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
    let written = tokio::task::spawn_blocking(move || newest_listed(&owned, &listed)).await.map_err(|e| e.to_string())?;
    Ok([moved, written].into_iter().flatten().fold(committed, SystemTime::max))
}

pub(crate) async fn judge_worktree(wt: &Path, now: SystemTime) -> Result<Verdict, String> {
    let touched = worktree_mtime(wt);
    if !touched.is_some_and(|t| is_idle(t, now, WORKTREE_IDLE)) {
        return Ok(Verdict::Keep("changed within 24 h"));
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
        Some(0) if !dirty => Ok(Verdict::Remove(main)),
        Some(0 | 1) => Ok(Verdict::Unmerged(Unmerged { main, reference, dirty, activity })),
        _ => Err("merge check failed".into()),
    }
}

pub(crate) async fn remove_worktree(main: &Path, wt: &Path) -> Result<(), String> {
    let target = wt.to_string_lossy().into_owned();
    let (code, _) = git(main, &["worktree", "remove", "--force", &target]).await?;
    if code != Some(0) {
        return Err("git worktree remove failed".into());
    }
    git(main, &["worktree", "prune"]).await?;
    Ok(())
}

fn status_entries(raw: &[u8]) -> Vec<([u8; 2], PathBuf)> {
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
        out.push((code, PathBuf::from(OsStr::from_bytes(&field[3..]))));
    }
    out
}

fn holds_git(dir: &Path, gone: &[PathBuf]) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        if gone.contains(&dir) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { return true };
        for entry in rd {
            seen += 1;
            let Ok((entry, kind)) = entry.and_then(|e| e.file_type().map(|t| (e, t))) else { return true };
            if seen >= WALK_CAP || entry.file_name() == ".git" {
                return true;
            }
            if kind.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    false
}

/// Why removing this worktree would take other work with it; `gone` are folders this run already removed.
pub(crate) async fn holds_other_work(wt: &Path, gone: &[PathBuf]) -> Result<Option<String>, String> {
    let real = wt.canonicalize().map_err(|e| e.to_string())?;
    let gone: Vec<PathBuf> = gone.iter().filter_map(|g| g.canonicalize().ok()).collect();
    let listed = git_bytes(wt, &["worktree", "list", "--porcelain", "-z"]).await?;
    for field in listed.split(|b| *b == 0) {
        let Some(path) = field.strip_prefix(b"worktree ") else { continue };
        let path = PathBuf::from(OsStr::from_bytes(path));
        let path = path.canonicalize().unwrap_or(path);
        if path != real && path.starts_with(&real) && !gone.contains(&path) {
            return Ok(Some("holds another worktree".into()));
        }
    }
    let status = git_bytes(wt, &["--no-optional-locks", "status", "--porcelain", "-z", "--ignored", "--untracked-files=normal"]).await?;
    let outside_git: Vec<PathBuf> = status_entries(&status).into_iter().filter(|(code, _)| code == b"??" || code == b"!!").map(|(_, p)| real.join(p)).collect();
    let found = tokio::task::spawn_blocking(move || outside_git.iter().any(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()) && holds_git(p, &gone))).await.map_err(|e| e.to_string())?;
    Ok(found.then(|| "holds a git repository".into()))
}

pub(crate) struct Loss {
    pub head: String,
    pub branch: String,
    pub uncommitted: usize,
    pub loose: Vec<String>,
    pub fingerprint: String,
}

fn hash_of(head: &str, branch: &str, loose: &str, status: &[u8], files: &[PathBuf]) -> String {
    let mut hash = Sha256::new();
    for part in [head.as_bytes(), branch.as_bytes(), loose.as_bytes(), status] {
        hash.update(part);
        hash.update([0]);
    }
    for file in files {
        let stat = file.symlink_metadata().map(|m| format!("{} {} {}", m.len(), m.mtime(), m.mtime_nsec())).unwrap_or_else(|_| "gone".into());
        hash.update(stat);
        hash.update([0]);
    }
    hex::encode(hash.finalize())
}

/// What removing this worktree would lose, and a fingerprint that changes whenever that does.
pub(crate) async fn loss_of(wt: &Path) -> Result<Loss, String> {
    let head = git_out(wt, &["rev-parse", "HEAD"]).await?;
    let branch = git_out(wt, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    let loose = git_out(wt, &["log", "--format=%h %s", "HEAD", "--not", "--branches", "--remotes", "--tags"]).await?;
    let status = git_bytes(wt, &["--no-optional-locks", "status", "--porcelain", "-z", "--untracked-files=all"]).await?;
    let files: Vec<PathBuf> = status_entries(&status).into_iter().map(|(_, p)| wt.join(p)).collect();
    let uncommitted = files.len();
    let lost = loose.lines().map(str::to_string).collect();
    let (h, b) = (head.clone(), branch.clone());
    let fingerprint = tokio::task::spawn_blocking(move || hash_of(&h, &b, &loose, &status, &files)).await.map_err(|e| e.to_string())?;
    Ok(Loss { head, branch, uncommitted, loose: lost, fingerprint })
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
    fn a_renamed_entry_takes_its_two_paths() {
        let got = status_entries(b"R  new\0a\0?? dir/\0!! target/\0");
        assert_eq!(got, vec![(*b"R ", PathBuf::from("new")), (*b"??", PathBuf::from("dir/")), (*b"!!", PathBuf::from("target/"))]);
    }
}
