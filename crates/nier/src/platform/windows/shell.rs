pub use crate::platform::shared::ScriptRun;
use super::not_built;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::process::Child;

/// ERROR_CANCELLED, what the administrator prompt returns when the person says no.
pub const DISMISSED_CODE: i64 = 1223;
pub const DISMISSED_LINE: &str = "The Windows administrator prompt was refused";

pub fn tar() -> Command {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Command::new(PathBuf::from(root).join("System32").join("tar.exe"))
}

pub fn open_file(_: &Path) -> io::Result<()> {
    Err(not_built("shell::open_file"))
}

pub fn display_available() -> bool {
    true
}

pub fn elevation_available() -> bool {
    true
}

pub fn script(_: &ScriptRun<'_>) -> io::Result<Child> {
    Err(not_built("shell::script"))
}
