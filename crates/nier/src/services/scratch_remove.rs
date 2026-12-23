use crate::db::now_ms;
use crate::services::proc_use::{self, Holder};
use crate::services::scratch_scan::{LEFTOVER, newest_mtime, unlinked_below};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, PartialEq)]
pub(crate) enum Removal {
    Removed,
    Held(Holder),
    Used,
}

pub(crate) fn holder_of_any(proc_root: &Path, scratch: &Path, paths: &[PathBuf]) -> io::Result<Option<Holder>> {
    let found = proc_use::holders(proc_root, &scratch.canonicalize()?, paths)?;
    Ok(paths.iter().find_map(|p| found.held.get(p).cloned()))
}

/// Renames the folder before the last check, so a build cannot start in it between that check and the deletion.
pub(crate) fn remove_build(scratch: &Path, dir: &Path, used: Option<SystemTime>, who: impl FnOnce(&[PathBuf]) -> io::Result<Option<Holder>>) -> io::Result<Removal> {
    if !unlinked_below(scratch, dir) {
        return Err(io::Error::other("leads out of the scratch folder"));
    }
    let dir = dir.canonicalize()?;
    let mut name = dir.file_name().ok_or_else(|| io::Error::other("has no name"))?.to_os_string();
    name.push(format!("{LEFTOVER}{}", now_ms()));
    let aside = dir.with_file_name(name);
    std::fs::rename(&dir, &aside)?;
    let kept = match who(&[dir.clone(), aside.clone()]) {
        Ok(Some(h)) => Ok(Removal::Held(h)),
        Ok(None) if used.is_some() && newest_mtime(&aside, 2) != used => Ok(Removal::Used),
        Ok(None) => return std::fs::remove_dir_all(&aside).map(|()| Removal::Removed),
        Err(e) => Err(e),
    };
    std::fs::rename(&aside, &dir)?;
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::proc_use::How;

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_folder_is_set_aside_checked_again_and_only_then_deleted() {
        let d = tempfile::tempdir().unwrap();
        let scratch = d.path().canonicalize().unwrap();
        let dir = scratch.join("target");
        std::fs::create_dir_all(dir.join("debug")).unwrap();
        std::fs::write(dir.join("debug/x"), "x").unwrap();
        let holder = Holder { pid: 1, comm: "cargo".into(), how: How::OpenFile };
        let got = remove_build(&scratch, &dir, None, |paths| {
            assert!(!paths[0].exists() && paths[1].join("debug/x").exists(), "{paths:?}");
            Ok(Some(holder.clone()))
        });
        assert_eq!(got.unwrap(), Removal::Held(holder.clone()));
        assert!(remove_build(&scratch, &dir, None, |_| Err(io::Error::other("no /proc"))).is_err());
        assert_eq!(remove_build(&scratch, &dir, Some(SystemTime::UNIX_EPOCH), |_| Ok(None)).unwrap(), Removal::Used);
        assert_eq!((names(&scratch), dir.join("debug/x").exists()), (vec!["target".to_string()], true));
        assert_eq!(remove_build(&scratch, &dir, newest_mtime(&dir, 2), |_| Ok(None)).unwrap(), Removal::Removed);
        assert!(names(&scratch).is_empty());
    }

    #[test]
    fn a_folder_reached_through_a_link_is_not_touched() {
        let d = tempfile::tempdir().unwrap();
        let scratch = d.path().join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::create_dir_all(d.path().join("outside/target")).unwrap();
        std::os::unix::fs::symlink(d.path().join("outside"), scratch.join("link")).unwrap();
        assert!(remove_build(&scratch, &scratch.join("link/target"), None, |_| Ok(None)).is_err());
        assert!(d.path().join("outside/target").exists());
    }
}
