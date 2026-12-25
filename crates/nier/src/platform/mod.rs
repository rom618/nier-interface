mod shared {
    use std::fs::File;
    use std::path::{Path, PathBuf};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct FileId {
        pub volume: u64,
        pub file: u64,
    }

    #[derive(Clone, Debug)]
    pub struct Proc {
        pub pid: u32,
        pub comm: String,
        pub cwd: PathBuf,
    }

    // Read by the Unix runner only, until the Windows one exists.
    #[cfg_attr(windows, allow(dead_code))]
    pub struct ScriptRun<'a> {
        pub end: &'a Path,
        pub script: &'a Path,
        pub sudo: bool,
        pub pkexec: &'a str,
        pub cwd: Option<&'a Path>,
        pub log: &'a File,
    }
}

pub mod term_wire;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
