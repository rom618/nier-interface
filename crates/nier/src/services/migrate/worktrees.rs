use std::path::{Path, PathBuf};

const SKIP: [&str; 5] = [".git", ".venv", "node_modules", "target", "__pycache__"];
const MAX_DEPTH: usize = 2;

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

pub fn find(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if gitdir_of(dir).is_some() {
        out.push(dir.to_path_buf());
    }
    if depth < MAX_DEPTH {
        for k in subdirs(dir) {
            out.extend(find(&k, depth + 1));
        }
    }
    out
}

pub fn all_in(work: &Path) -> Vec<PathBuf> {
    subdirs(work).iter().flat_map(|k| find(k, 1)).collect()
}

pub fn repair(dir: &Path) -> Result<(), String> {
    let gitdir = gitdir_of(dir).ok_or("no worktree .git file")?;
    if !gitdir.exists() {
        return Err("its repository is gone; repair by hand".into());
    }
    let common = gitdir.parent().and_then(Path::parent).ok_or("bad gitdir")?;
    let out = std::process::Command::new("git").arg("--git-dir").arg(common).args(["worktree", "repair"]).arg(dir).output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_worktree_files_within_depth_and_ignores_submodules() {
        let d = tempfile::tempdir().unwrap();
        let mk = |p: &str, content: &str| {
            let dir = d.path().join(p);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(".git"), content).unwrap();
        };
        mk("wt/a", "gitdir: /r/.git/worktrees/a\n");
        mk("wt/sub", "gitdir: ../.git/modules/sub\n");
        mk("deep/x/y/z", "gitdir: /r/.git/worktrees/z\n");
        mk("top", "gitdir: /r/.git/worktrees/top\n");
        let rel: Vec<String> = all_in(d.path()).iter().map(|p| p.strip_prefix(d.path()).unwrap().display().to_string()).collect();
        assert_eq!(rel, vec!["top", "wt/a"]);
    }
}
