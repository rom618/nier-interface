//! Log files. Nothing here fails: the server runs even when its log cannot be written.

use crate::platform::files;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;

const TURN_ABOVE: u64 = 10 * 1024 * 1024;
const KEPT: u32 = 5;

pub struct Logs(PathBuf);

impl Logs {
    pub fn new(home: &Path) -> Self {
        let dir: PathBuf = [".local", "state", "nier", "logs"].iter().fold(home.to_path_buf(), |dir, part| dir.join(part));
        let _ = files::create_private_dir(&dir);
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.log"))
    }

    pub fn open(&self, name: &str) -> Option<File> {
        OpenOptions::new().create(true).append(true).open(self.path(name)).ok()
    }

    /// Renames a large log to `.1`, the older ones one step further, and drops the sixth.
    pub fn turn(&self, name: &str) {
        let path = self.path(name);
        if std::fs::metadata(&path).map_or(true, |m| m.len() <= TURN_ABOVE) {
            return;
        }
        let old = |n: u32| self.0.join(format!("{name}.log.{n}"));
        let _ = std::fs::remove_file(old(KEPT));
        for n in (1..KEPT).rev() {
            let _ = std::fs::rename(old(n), old(n + 1));
        }
        let _ = std::fs::rename(&path, old(1));
    }

    /// A line of the supervisor itself, in the server's log.
    pub fn note(&self, message: &str) {
        if let Some(mut file) = self.open("serve") {
            let _ = writeln!(file, "{} nierw: {message}", OffsetDateTime::now_utc());
        }
    }
}
