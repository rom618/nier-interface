use std::path::{Path, PathBuf};

const DELETED_SUFFIX: &str = " (deleted)";

pub fn home() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).ok_or("HOME is not set")?;
    Ok(PathBuf::from(home))
}

pub fn state_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    Ok(home()?.join(".local/state"))
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    Some(home().ok()?.join(".config"))
}

pub fn startup() {}

pub fn running_exe() -> Result<PathBuf, String> {
    let link = std::fs::read_link("/proc/self/exe").map_err(|e| format!("/proc/self/exe: {e}"))?;
    let text = link.to_string_lossy();
    Ok(PathBuf::from(text.strip_suffix(DELETED_SUFFIX).unwrap_or(&text)))
}

pub fn file_id(path: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

pub fn running_file_id() -> Result<(u64, u64), String> {
    file_id(Path::new("/proc/self/exe")).map_err(|e| format!("/proc/self/exe: {e}"))
}

pub fn installed_bin() -> Result<PathBuf, String> {
    Ok(home()?.join(".local/bin/nier-client"))
}

pub fn relaunch(exe: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let err = std::process::Command::new(exe).args(std::env::args_os().skip(1)).exec();
    Err(format!("cannot start {}: {err}", exe.display()))
}
