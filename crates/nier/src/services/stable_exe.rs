use crate::platform::files;
use std::path::{Path, PathBuf};

pub fn install(exe: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let dest = dir.join(files::exe_name("nier"));
    let tmp = dir.join(format!("nier.tmp-{}", std::process::id()));
    std::fs::copy(exe, &tmp)?;
    if let Err(e) = files::replace_exe(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(dest)
}

pub fn for_workers(exe: &Path, dir: &Path) -> PathBuf {
    match install(exe, dir) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, dir = %dir.display(), "workers keep the build path of nier, a rebuild can break their hooks");
            exe.to_path_buf()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn copy_survives_the_build_file_being_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let build = dir.path().join("build-nier");
        std::fs::write(&build, b"v1").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&build, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bin = dir.path().join("bin");
        let p = for_workers(&build, &bin);
        assert_eq!(p, bin.join(files::exe_name("nier")));
        std::fs::remove_file(&build).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"v1");
        #[cfg(unix)]
        assert!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o111 != 0);
        std::fs::write(&build, b"v2").unwrap();
        install(&build, &bin).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"v2");
        assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 1);
    }

    #[test]
    fn falls_back_to_the_build_path_when_the_copy_fails() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone");
        assert_eq!(for_workers(&missing, &dir.path().join("bin")), missing);
    }
}
