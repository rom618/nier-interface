use std::path::{Component, Path, PathBuf};
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const SKIP: [&str; 5] = [".git", ".venv", "node_modules", "target", "__pycache__"];
const MAX_DEPTH: usize = 3;
const GIT_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Worktree,
    Repo,
}

fn gitdir_of(dir: &Path) -> Option<PathBuf> {
    let git = dir.join(".git");
    if !std::fs::symlink_metadata(&git).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let text = std::fs::read_to_string(&git).ok()?;
    let target = PathBuf::from(text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim());
    let target = if target.is_absolute() { target } else { dir.join(target) };
    (target.parent()?.file_name()? == "worktrees").then_some(target)
}

fn has_worktrees(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir.join(".git")).is_ok_and(|m| m.is_dir()) && dir.join(".git").join("worktrees").is_dir()
}

fn kind_of(dir: &Path) -> Option<Kind> {
    if gitdir_of(dir).is_some() {
        Some(Kind::Worktree)
    } else if has_worktrees(dir) {
        Some(Kind::Repo)
    } else {
        None
    }
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut kids: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !SKIP.contains(&e.file_name().to_string_lossy().as_ref()))
        .map(|e| e.path())
        .collect();
    kids.sort();
    kids
}

pub fn find(dir: &Path, depth: usize) -> Vec<(PathBuf, Kind)> {
    let mut out = Vec::new();
    if let Some(kind) = kind_of(dir) {
        out.push((dir.to_path_buf(), kind));
    }
    if depth < MAX_DEPTH {
        for k in subdirs(dir) {
            out.extend(find(&k, depth + 1));
        }
    }
    out
}

pub fn all_in(work: &Path) -> Vec<(PathBuf, Kind)> {
    let mut found: Vec<(PathBuf, Kind)> = subdirs(work).iter().flat_map(|k| find(k, 1)).collect();
    found.sort_by_key(|(_, kind)| *kind == Kind::Repo);
    found
}

fn git_output(cmd: &mut Command) -> Result<Output, String> {
    git_output_within(cmd, GIT_LIMIT)
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    })
}

fn git_output_within(cmd: &mut Command, limit: Duration) -> Result<Output, String> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).env("GIT_TERMINAL_PROMPT", "0").spawn().map_err(|e| format!("git: {e}"))?;
    let (stdout, stderr) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("git: {e}"))? {
            break status;
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("git timed out after {} s", limit.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok(Output { status, stdout: stdout.join().unwrap_or_default(), stderr: stderr.join().unwrap_or_default() })
}

pub fn repair(dir: &Path, kind: Kind, relocate: &dyn Fn(&Path) -> Option<PathBuf>) -> Result<(), String> {
    let mut git = Command::new("git");
    match kind {
        Kind::Repo => git.arg("-C").arg(dir).args(["worktree", "repair"]),
        Kind::Worktree => {
            let gitdir = gitdir_of(dir).ok_or("no worktree .git file")?;
            let gitdir = if gitdir.exists() { gitdir } else { relocate(&gitdir).filter(|g| g.exists()).ok_or("its repository is gone; repair by hand")? };
            let common = gitdir.parent().and_then(Path::parent).ok_or("bad gitdir")?;
            git.arg("--git-dir").arg(common).args(["worktree", "repair"]).arg(dir)
        }
    };
    let out = git_output(&mut git)?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn git_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if std::fs::symlink_metadata(dir.join(".git")).is_ok_and(|m| m.is_file()) {
        out.push(dir.to_path_buf());
    }
    for k in subdirs(dir) {
        git_files(&k, out);
    }
}

fn repair_submodule(dir: &Path, unlocate: &dyn Fn(&Path) -> Option<PathBuf>) -> Result<Option<String>, String> {
    let text = std::fs::read_to_string(dir.join(".git")).map_err(|e| e.to_string())?;
    let Some(line) = text.lines().find_map(|l| l.strip_prefix("gitdir:")) else { return Ok(None) };
    let rel = PathBuf::from(line.trim());
    if rel.parent().and_then(Path::file_name).is_some_and(|n| n == "worktrees") {
        return Ok(None);
    }
    let linked = rel.is_absolute() || dir.join(&rel).exists();
    let module = if rel.is_absolute() {
        rel.clone()
    } else if linked {
        normalize(&dir.join(&rel))
    } else {
        let Some(old) = unlocate(dir) else { return Ok(None) };
        normalize(&old.join(&rel))
    };
    if !module.exists() {
        return Ok(Some(format!("WARN submodule {}: its git folder {} is gone; repair by hand", dir.display(), module.display())));
    }
    if !linked {
        std::fs::write(dir.join(".git"), format!("gitdir: {}\n", module.display())).map_err(|e| e.to_string())?;
    }
    let config = module.join("config");
    let out = git_output(Command::new("git").arg("config").arg("--file").arg(&config).arg("core.worktree"))?;
    if out.status.success() {
        let value = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        let current = if value.is_absolute() { value } else { normalize(&module.join(value)) };
        if current != dir {
            let set = git_output(Command::new("git").arg("config").arg("--file").arg(&config).arg("core.worktree").arg(dir))?;
            if !set.status.success() {
                return Err(String::from_utf8_lossy(&set.stderr).trim().to_string());
            }
        }
    }
    Ok(None)
}

/// Points the `.git` file and `core.worktree` of every submodule under `root` at its current place; returns one WARN line per failure.
pub fn repair_submodules(root: &Path, unlocate: &dyn Fn(&Path) -> Option<PathBuf>) -> Vec<String> {
    let mut dirs = Vec::new();
    git_files(root, &mut dirs);
    dirs.iter()
        .filter_map(|dir| match repair_submodule(dir, unlocate) {
            Ok(warn) => warn,
            Err(e) => Some(format!("WARN submodule {}: {e}", dir.display())),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_resolves_dots_lexically() {
        assert_eq!(normalize(Path::new("/a/b/c/../../d/./e")), PathBuf::from("/a/d/e"));
    }

    #[test]
    fn finds_worktrees_within_three_levels_then_repos_with_worktrees_and_ignores_submodules() {
        let d = tempfile::tempdir().unwrap();
        let mk = |p: &str, content: &str| {
            let dir = d.path().join(p);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(".git"), content).unwrap();
        };
        mk("wt/a", "gitdir: /r/.git/worktrees/a\n");
        mk("wt/sub", "gitdir: ../.git/modules/sub\n");
        mk("deep/x/y/z", "gitdir: /r/.git/worktrees/z\n");
        mk("deep/x/y", "gitdir: /r/.git/worktrees/y\n");
        mk("top", "gitdir: /r/.git/worktrees/top\n");
        std::fs::create_dir_all(d.path().join("repo/.git/worktrees/a")).unwrap();
        std::fs::create_dir_all(d.path().join("lone/.git/objects")).unwrap();
        let rel: Vec<(String, Kind)> = all_in(d.path()).into_iter().map(|(p, k)| (crate::platform::dirs::slashed(p.strip_prefix(d.path()).unwrap()), k)).collect();
        let want = [("deep/x/y", Kind::Worktree), ("top", Kind::Worktree), ("wt/a", Kind::Worktree), ("repo", Kind::Repo)];
        assert_eq!(rel, want.map(|(p, k)| (p.to_string(), k)));
    }

    #[test]
    fn git_output_kills_a_command_past_its_limit() {
        let started = Instant::now();
        let err = git_output_within(Command::new("sh").arg("-c").arg("sleep 5"), Duration::from_millis(100)).unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(3));
        let ok = git_output_within(Command::new("sh").arg("-c").arg("echo hi"), Duration::from_secs(5)).unwrap();
        assert!(ok.status.success() && ok.stdout == b"hi\n");
    }
}
