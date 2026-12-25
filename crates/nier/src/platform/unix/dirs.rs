use std::io;
use std::path::{Path, PathBuf};

pub const LIST_SEP: char = ':';

pub fn home_opt() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
}

pub fn canonical(p: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(p)
}

/// A relative path as the API and the database spell it, with `/`.
pub fn slashed(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn hostname() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|h| h.trim().to_string()).ok().filter(|h| !h.is_empty())
}

pub fn machine_name() -> Option<String> {
    std::fs::read_to_string("/etc/hostname").map(|h| h.trim().to_string()).ok()
}
