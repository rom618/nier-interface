use crate::services::proc_use::{self, Holder};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) const PROC: &str = "/proc";
const WALK_CAP: usize = 1_000_000;
const SCAN_DEPTH: u8 = 3;
const RUSTC_INFO: &str = ".rustc_info.json";
const CACHEDIR_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

pub fn is_cache_tag(content: &[u8]) -> bool {
    content.starts_with(CACHEDIR_SIGNATURE)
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

pub(crate) fn checkout(dir: &Path, depth: u8, out: &mut Vec<Found>) {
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

pub(crate) fn holders_of(proc_root: &Path, scratch: &Path, paths: &[PathBuf]) -> std::io::Result<HashMap<PathBuf, Holder>> {
    let scratch = scratch.canonicalize()?;
    let real: Vec<(&PathBuf, PathBuf)> = paths.iter().filter_map(|p| Some((p, p.canonicalize().ok()?))).collect();
    let canonical: Vec<PathBuf> = real.iter().map(|(_, c)| c.clone()).collect();
    let scope = if canonical.iter().all(|c| c.starts_with(&scratch)) { scratch.as_path() } else { Path::new("/") };
    let held = proc_use::holders(proc_root, scope, &canonical)?;
    Ok(real.into_iter().filter_map(|(p, c)| Some((p.clone(), held.get(&c)?.clone()))).collect())
}

pub(crate) fn topic_dirs(scratch: &Path) -> Vec<(i64, PathBuf)> {
    let mut out: Vec<(i64, PathBuf)> = subdirs(scratch).into_iter().filter_map(|p| Some((p.file_name()?.to_str()?.parse().ok()?, p))).collect();
    out.sort();
    out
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
