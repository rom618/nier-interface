use crate::db::now_ms;
use crate::platform::{dirs, files};
use crate::services::proc_use::{self, Holder};
use crate::services::scratch_scan::{ASIDE, last_used, repository_in, subdirs, unlinked_below};
use std::fs::{File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

pub(crate) const BUILDING: &str = "in use: a build holds its lock";
const ELSEWHERE: &str = "on another filesystem than its work folder";
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, PartialEq)]
pub(crate) enum Removal {
    Removed,
    Held(Holder),
    Used,
    Kept(&'static str),
}

pub(crate) fn holder_of_any(proc_root: &Path, scratch: &Path, paths: &[PathBuf]) -> io::Result<Option<Holder>> {
    let found = proc_use::holders(proc_root, &dirs::canonical(scratch)?, paths)?;
    Ok(paths.iter().find_map(|p| found.held.get(p).cloned()))
}

/// Takes the lock cargo holds while it builds, in every profile; None when a build has one.
fn lock_builds(dir: &Path) -> io::Result<Option<Vec<File>>> {
    let profiles = subdirs(dir);
    let below: Vec<PathBuf> = profiles.iter().flat_map(|p| subdirs(p)).collect();
    let mut held = Vec::new();
    for lock in profiles.iter().chain(&below).map(|p| p.join(".cargo-lock")) {
        let file = match File::open(&lock) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        match file.try_lock() {
            Ok(()) => held.push(file),
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
    Ok(Some(held))
}

/// Every check runs while cargo's locks are held, so no build can start between them and the deletion.
pub(crate) fn remove_build(scratch: &Path, work: &Path, dir: &Path, used: Option<SystemTime>, who: impl FnOnce(&[PathBuf]) -> io::Result<Option<Holder>>) -> io::Result<Removal> {
    if !unlinked_below(scratch, dir) {
        return Err(io::Error::other("leads out of the scratch folder"));
    }
    let dir = dirs::canonical(dir)?;
    let parent = dir.parent().ok_or_else(|| io::Error::other("has no parent"))?.to_path_buf();
    let aside = dirs::canonical(work)?.join(format!("{ASIDE}{}-{}", now_ms(), NEXT.fetch_add(1, Ordering::Relaxed)));
    if let Some(reason) = repository_in(&dir, &[], None) {
        return Ok(Removal::Kept(reason));
    }
    let Some(_locks) = lock_builds(&dir)? else { return Ok(Removal::Kept(BUILDING)) };
    if let Some(h) = who(std::slice::from_ref(&dir))? {
        return Ok(Removal::Held(h));
    }
    if used.is_some() && last_used(&dir) != used {
        return Ok(Removal::Used);
    }
    // The parent keeps its date: it is part of when a worktree last changed.
    let date = parent.symlink_metadata()?.modified()?;
    match std::fs::rename(&dir, &aside) {
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            let path = dir.to_string_lossy();
            tracing::warn!(target: "applog", component = "scratch_remove", path = %path, "build folder on another filesystem, not removed");
            return Ok(Removal::Kept(ELSEWHERE));
        }
        moved => moved?,
    }
    let removed = std::fs::remove_dir_all(&aside);
    files::set_dir_mtime(&parent, date)?;
    removed.map(|()| Removal::Removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::proc_use::How;
    use crate::services::scratch_scan::HOLDS_REPOSITORY;

    struct Fx {
        _dir: tempfile::TempDir,
        scratch: PathBuf,
        work: PathBuf,
        target: PathBuf,
    }

    fn fixture() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dirs::canonical(dir.path()).unwrap();
        let work = scratch.join("5/work");
        let target = work.join("repo/target");
        std::fs::create_dir_all(target.join("debug")).unwrap();
        std::fs::write(target.join("debug/x"), "x").unwrap();
        Fx { _dir: dir, scratch, work, target }
    }

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }

    fn remove(f: &Fx, used: Option<SystemTime>, who: impl FnOnce(&[PathBuf]) -> io::Result<Option<Holder>>) -> io::Result<Removal> {
        remove_build(&f.scratch, &f.work, &f.target, used, who)
    }

    #[test]
    fn a_folder_is_checked_where_it_is_before_it_is_set_aside_and_deleted() {
        let f = fixture();
        let holder = Holder { pid: 1, comm: "cargo".into(), how: How::OpenFile };
        let got = remove(&f, None, |paths| {
            assert!(paths == std::slice::from_ref(&f.target) && f.target.join("debug/x").exists() && names(&f.work) == ["repo"], "{paths:?}");
            Ok(Some(holder.clone()))
        });
        assert_eq!(got.unwrap(), Removal::Held(holder.clone()));
        assert!(remove(&f, None, |_| Err(io::Error::other("no /proc"))).is_err());
        assert_eq!(remove(&f, Some(SystemTime::UNIX_EPOCH), |_| Ok(None)).unwrap(), Removal::Used);
        assert_eq!((names(&f.work), f.target.join("debug/x").exists()), (vec!["repo".to_string()], true));
        assert_eq!(remove(&f, last_used(&f.target), |_| Ok(None)).unwrap(), Removal::Removed);
        assert!(!f.target.exists() && names(&f.work) == ["repo"]);
    }

    #[test]
    fn a_lock_held_in_any_profile_keeps_the_folder() {
        let f = fixture();
        let profile = f.target.join("x86_64-unknown-linux-gnu/debug");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join(".cargo-lock"), "").unwrap();
        let held = File::open(profile.join(".cargo-lock")).unwrap();
        held.try_lock().unwrap();
        assert_eq!(remove(&f, None, |_| Ok(None)).unwrap(), Removal::Kept(BUILDING));
        assert!(f.target.join("debug/x").exists());
        // Not drop: a child forked by another test still shares the lock until it execs.
        held.unlock().unwrap();
        assert_eq!(remove(&f, None, |_| Ok(None)).unwrap(), Removal::Removed);
    }

    #[test]
    fn a_repository_inside_keeps_the_folder_under_its_own_name() {
        let f = fixture();
        std::fs::create_dir_all(f.target.join("debug/deep/clone/.git")).unwrap();
        assert_eq!(remove(&f, None, |_| Ok(None)).unwrap(), Removal::Kept(HOLDS_REPOSITORY));
        assert!(f.target.join("debug/deep/clone/.git").exists() && names(&f.work) == ["repo"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_on_another_filesystem_than_the_work_folder_is_kept() {
        let f = fixture();
        let other = tempfile::tempdir_in("/dev/shm").unwrap();
        assert_eq!(remove_build(&f.scratch, other.path(), &f.target, None, |_| Ok(None)).unwrap(), Removal::Kept(ELSEWHERE));
        assert!(f.target.join("debug/x").exists() && names(other.path()).is_empty());
    }

    #[test]
    fn a_folder_reached_through_a_link_is_not_touched() {
        let d = tempfile::tempdir().unwrap();
        let scratch = d.path().join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::create_dir_all(d.path().join("outside/target")).unwrap();
        crate::platform::files::replace_dir_link(&d.path().join("outside"), &scratch.join("link")).unwrap();
        assert!(remove_build(&scratch, &scratch, &scratch.join("link/target"), None, |_| Ok(None)).is_err());
        assert!(d.path().join("outside/target").exists());
    }
}
