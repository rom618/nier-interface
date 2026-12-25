use std::collections::HashMap;
use std::path::PathBuf;

#[cfg(unix)]
mod procfs;
#[cfg(unix)]
pub use procfs::holders;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    OpenFile,
    Cwd,
    Exe,
    Map,
    Arg,
    Env,
}

impl How {
    pub fn label(self) -> &'static str {
        match self {
            How::OpenFile => "open file",
            How::Cwd => "cwd",
            How::Exe => "program",
            How::Map => "mapped file",
            How::Arg => "arguments",
            How::Env => "CARGO_TARGET_DIR",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub comm: String,
    pub how: How,
}

impl Holder {
    pub fn reason(&self) -> String {
        format!("in use: {} pid {} ({})", self.comm, self.pid, self.how.label())
    }
}

#[derive(Debug, Default)]
pub struct Holders {
    pub held: HashMap<PathBuf, Holder>,
    /// Processes of this user whose files could not be read: they count as using nothing.
    pub unreadable: usize,
}
