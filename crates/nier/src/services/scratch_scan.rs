use crate::platform::dirs;
use crate::platform::files::{self, FileId};
use crate::services::proc_use::{self, Holders};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) const PROC: &str = "/proc";
pub(crate) const WALK_CAP: usize = 1_000_000;
const SCAN_DEPTH: u8 = 3;
pub(crate) const ASIDE: &str = ".nier-removing-";
const RUSTC_INFO: &str = ".rustc_info.json";
const CACHEDIR_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
const BY_CARGO: &[u8] = b"created by cargo";
const CARGO_FILES: [&str; 4] = [RUSTC_INFO, "CACHEDIR.TAG", ".cargo-lock", ".future-incompat-report.json"];
const CARGO_DIRS: [&str; 5] = ["debug", "release", "doc", "package", "tmp"];
const PROFILE_MARK: &str = ".fingerprint";

pub fn is_cache_tag(content: &[u8]) -> bool {
    content.starts_with(CACHEDIR_SIGNATURE)
}

pub fn is_cargo_tag(content: &[u8]) -> bool {
    is_cache_tag(content) && content.windows(BY_CARGO.len()).any(|w| w == BY_CARGO)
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

/// When a build folder was last written: `cargo --target X` writes one level deeper than the rest.
pub(crate) fn last_used(target: &Path) -> Option<SystemTime> {
    let profiles = subdirs(target).into_iter().flat_map(|triple| subdirs(&triple));
    let written = profiles.flat_map(|p| [p.join("deps"), p.join(".fingerprint")]).filter_map(|p| newest_mtime(&p, 0));
    newest_mtime(target, 2).map(|at| written.fold(at, SystemTime::max))
}

pub(crate) fn tree_bytes(root: &Path) -> i64 {
    let mut stack = vec![root.to_path_buf()];
    let mut linked: HashSet<FileId> = HashSet::new();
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
            } else {
                let (bytes, shared) = files::allocated(&entry.path(), &meta);
                if shared.is_none_or(|id| linked.insert(id)) {
                    total += bytes;
                }
            }
        }
    }
    i64::try_from(total).unwrap_or(i64::MAX)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Target,
    Worktree,
    Leftover,
    Plain,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    pub kind: Kind,
    pub path: PathBuf,
    pub depth: u8,
}

fn real_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

fn real_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn has_git(dir: &Path) -> bool {
    dir.join(".git").symlink_metadata().is_ok()
}

fn is_profile(dir: &Path) -> bool {
    !has_git(dir) && real_dir(&dir.join(PROFILE_MARK))
}

fn entries(dir: &Path) -> Option<Vec<(String, std::fs::FileType, PathBuf)>> {
    std::fs::read_dir(dir).ok()?.map(|e| e.ok().and_then(|e| Some((e.file_name().into_string().ok()?, e.file_type().ok()?, e.path())))).collect()
}

fn is_triple(dir: &Path) -> bool {
    !has_git(dir) && entries(dir).is_some_and(|all| all.iter().any(|(_, t, p)| t.is_dir() && is_profile(p)) && all.iter().all(|(name, t, p)| is_cargo_output(name, *t, p)))
}

fn is_cargo_output(name: &str, kind: std::fs::FileType, path: &Path) -> bool {
    if kind.is_file() {
        return CARGO_FILES.contains(&name);
    }
    kind.is_dir() && (CARGO_DIRS.contains(&name) || is_profile(path))
}

pub(crate) fn is_target(dir: &Path) -> bool {
    let tag = dir.join("CACHEDIR.TAG");
    let marked = real_file(&dir.join(RUSTC_INFO)) || (real_file(&tag) && read_head(&tag).is_ok_and(|h| is_cargo_tag(&h)));
    marked && !has_git(dir) && entries(dir).is_some_and(|all| all.iter().all(|(name, t, p)| is_cargo_output(name, *t, p) || (t.is_dir() && is_triple(p))))
}

/// A name `remove_build` gives: `.nier-removing-<ms>-<n>`.
fn is_aside(dir: &Path) -> bool {
    let rest = dir.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(ASIDE));
    rest.and_then(|r| r.split_once('-')).is_some_and(|(at, n)| [at, n].iter().all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())))
}

fn is_bare_repository(dir: &Path) -> bool {
    real_file(&dir.join("HEAD")) && real_dir(&dir.join("objects")) && real_dir(&dir.join("refs"))
}

fn is_submodule_link(git: &Path, store: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(git) else { return false };
    let to = text.strip_prefix("gitdir:").and_then(|to| dirs::canonical(&git.parent()?.join(to.trim())).ok());
    to.is_some_and(|to| to.starts_with(store))
}

pub(crate) const HOLDS_REPOSITORY: &str = "holds a git repository";
pub(crate) const TOO_MANY_FILES: &str = "too many files to check";

/// Why a repository in `root` keeps it, or cannot be ruled out. For a worktree, `store` is where git keeps its own submodules.
pub(crate) fn repository_in(root: &Path, skip: &[PathBuf], store: Option<&Path>) -> Option<&'static str> {
    repository_within(WALK_CAP, root, skip, store)
}

fn repository_within(cap: usize, root: &Path, skip: &[PathBuf], store: Option<&Path>) -> Option<&'static str> {
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        if skip.contains(&dir) {
            continue;
        }
        if is_bare_repository(&dir) {
            return Some(HOLDS_REPOSITORY);
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { return Some(HOLDS_REPOSITORY) };
        for entry in rd {
            seen += 1;
            let Ok((entry, kind)) = entry.and_then(|e| e.file_type().map(|t| (e, t))) else { return Some(HOLDS_REPOSITORY) };
            if seen > cap {
                refuse(root, TOO_MANY_FILES);
                return Some(TOO_MANY_FILES);
            }
            if entry.file_name() == ".git" {
                let own = store.is_some_and(|store| dir == root || (kind.is_file() && is_submodule_link(&entry.path(), store)));
                if !own {
                    return Some(HOLDS_REPOSITORY);
                }
            } else if kind.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    None
}

fn classify(dir: &Path) -> Kind {
    if is_target(dir) {
        return Kind::Target;
    }
    let git = dir.join(".git");
    if real_file(&git) && read_head(&git).is_ok_and(|h| h.starts_with(b"gitdir:")) {
        return Kind::Worktree;
    }
    Kind::Plain
}

fn has_git_dir(dir: &Path) -> bool {
    real_dir(&dir.join(".git"))
}

/// Cargo fills `targetXXXXXX`, then renames it to `target`: Windows refuses while a file in it is open.
fn becomes_target(name: &str) -> bool {
    cfg!(windows) && name.strip_prefix("target").is_some_and(|end| end.len() == 6 && end.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn visible_subdirs(dir: &Path) -> Vec<PathBuf> {
    subdirs(dir)
        .into_iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n != "node_modules" && !n.starts_with('.') && !becomes_target(n)))
        .collect()
}

fn refuse(path: &Path, why: &str) {
    let path = path.to_string_lossy();
    tracing::warn!(target: "applog", component = "scratch_sweep", path = %path, why, "left alone");
}

pub(crate) fn unlinked_below(root: &Path, path: &Path) -> bool {
    let (Ok(rel), Ok(real_root), Ok(real)) = (path.strip_prefix(root), dirs::canonical(root), dirs::canonical(path)) else { return false };
    real == real_root.join(rel)
}

fn claude_worktrees(dir: &Path, depth: u8, out: &mut Vec<Found>) {
    let claude = dir.join(".claude");
    let worktrees = claude.join("worktrees");
    if let Some(link) = [&claude, &worktrees].into_iter().find(|p| p.is_symlink()) {
        return refuse(link, "a link");
    }
    for child in subdirs(&worktrees) {
        match classify(&child) {
            Kind::Target => out.push(Found { kind: Kind::Target, path: child, depth: depth + 1 }),
            Kind::Worktree => {
                out.push(Found { kind: Kind::Worktree, path: child.clone(), depth: depth + 1 });
                checkout(&child, depth + 1, out);
            }
            Kind::Leftover | Kind::Plain => {}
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
            Kind::Leftover | Kind::Plain => {}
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
            Kind::Leftover | Kind::Plain => {}
        }
    }
    claude_worktrees(dir, depth, out);
}

pub(crate) fn find(work: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    if work.is_symlink() {
        refuse(work, "a link");
        return out;
    }
    scan(work, 0, &mut out);
    out.extend(subdirs(work).into_iter().filter(|p| is_aside(p)).map(|path| Found { kind: Kind::Leftover, path, depth: 1 }));
    out.retain(|f| {
        let inside = unlinked_below(work, &f.path);
        if !inside {
            refuse(&f.path, "leads out of the work folder");
        }
        inside
    });
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn read_head(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)?.take(256).read_to_end(&mut buf)?;
    Ok(buf)
}

pub(crate) fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    out.sort();
    out
}

pub(crate) fn holders_of(proc_root: &Path, scratch: &Path, paths: &[PathBuf]) -> std::io::Result<Holders> {
    let scratch = dirs::canonical(scratch)?;
    let real: Vec<(&PathBuf, PathBuf)> = paths.iter().filter_map(|p| Some((p, dirs::canonical(p).ok()?))).collect();
    let canonical: Vec<PathBuf> = real.iter().map(|(_, c)| c.clone()).collect();
    let scope = if canonical.iter().all(|c| c.starts_with(&scratch)) { scratch.as_path() } else { Path::new("/") };
    let found = proc_use::holders(proc_root, scope, &canonical)?;
    let held = real.into_iter().filter_map(|(p, c)| Some((p.clone(), found.held.get(&c)?.clone()))).collect();
    Ok(Holders { held, unreadable: found.unreadable })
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
    fn a_folder_too_large_to_walk_says_so_rather_than_naming_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..3 {
            std::fs::write(dir.path().join(format!("f{n}")), "").unwrap();
        }
        assert_eq!(repository_within(3, dir.path(), &[], None), None);
        assert_eq!(repository_within(2, dir.path(), &[], None), Some(TOO_MANY_FILES));
    }

    #[test]
    fn the_cargo_cache_tag_signature_is_recognised() {
        assert!(is_cache_tag(b"Signature: 8a477f597d28d172789f06886806bc55\n# comment"));
        assert!(!is_cache_tag(b"Signature: 00000000000000000000000000000000"));
        assert!(!is_cache_tag(b""));
    }

    const BY_CARGO_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";

    #[test]
    fn only_cargo_writes_a_cargo_tag() {
        assert!(is_cargo_tag(BY_CARGO_TAG.as_bytes()));
        assert!(!is_cargo_tag(b"Signature: 8a477f597d28d172789f06886806bc55"));
        assert!(!is_cargo_tag(b"# created by cargo"));
    }

    #[test]
    fn classify_tells_targets_worktrees_and_plain_folders_apart() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("t");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("CACHEDIR.TAG"), BY_CARGO_TAG).unwrap();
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
        std::fs::write(dir.join("CACHEDIR.TAG"), BY_CARGO_TAG).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_target_cargo_has_not_named_yet_is_not_opened() {
        let d = tempfile::tempdir().unwrap();
        for name in ["target", "targetAb12Cd", "target-linux", "targets"] {
            mk_target(&d.path().join("repo").join(name));
        }
        let mut names: Vec<String> = visible_subdirs(&d.path().join("repo")).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["target", "target-linux", "targets"]);

        let fresh = d.path().join("repo").join("targetAb12Cd");
        let tag = std::fs::File::open(fresh.join("CACHEDIR.TAG")).unwrap();
        assert_eq!(std::fs::rename(&fresh, d.path().join("named")).unwrap_err().raw_os_error(), Some(5));
        drop(tag);
        std::fs::rename(&fresh, d.path().join("named")).unwrap();
    }

    fn mk_worktree(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(".git"), "gitdir: /x/.git/worktrees/w\n").unwrap();
    }

    fn found(work: &Path) -> Vec<(Kind, String, u8)> {
        find(work).into_iter().map(|f| (f.kind, crate::platform::dirs::slashed(f.path.strip_prefix(work).unwrap()), f.depth)).collect()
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
    fn a_path_reached_through_a_link_is_not_below_its_root() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("real/inside")).unwrap();
        std::fs::create_dir_all(d.path().join("out/t")).unwrap();
        crate::platform::files::replace_dir_link(&d.path().join("real"), &d.path().join("alias")).unwrap();
        crate::platform::files::replace_dir_link(&d.path().join("out"), &d.path().join("real/link")).unwrap();
        assert!(unlinked_below(&d.path().join("alias"), &d.path().join("alias/inside")));
        assert!(!unlinked_below(&d.path().join("real"), &d.path().join("real/link/t")));
        assert!(!unlinked_below(&d.path().join("real"), &d.path().join("real/link")));
    }

    #[cfg(unix)]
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
