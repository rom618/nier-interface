use std::path::{Path, PathBuf};

/// A path as an `sh` script can name it: Git's shell reads a backslash as an escape.
pub fn sh_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// A program running `body` as an `sh` script; on Windows a `.cmd` file hands it to the shell of Git.
pub fn fake_program(dir: &Path, name: &str, body: &str) -> PathBuf {
    let text = format!("#!/bin/sh\n{body}\n");
    #[cfg(unix)]
    {
        let program = dir.join(name);
        std::fs::write(&program, text).unwrap();
        make_executable(&program);
        program
    }
    #[cfg(windows)]
    {
        std::fs::write(dir.join(format!("{name}.sh")), text).unwrap();
        let program = dir.join(format!("{name}.cmd"));
        std::fs::write(&program, format!("@\"%ProgramFiles%\\Git\\bin\\sh.exe\" \"%~dp0{name}.sh\" %*\r\n")).unwrap();
        program
    }
}

pub fn make_executable(path: &Path) {
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    #[cfg(windows)]
    let _ = path;
}
