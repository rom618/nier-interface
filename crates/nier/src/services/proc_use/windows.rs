use super::Holders;
use std::path::{Path, PathBuf};

/// An error keeps every build folder.
pub fn holders(_: &Path, _: &Path, _: &[PathBuf]) -> std::io::Result<Holders> {
    Err(crate::platform::not_built("proc_use::holders"))
}
