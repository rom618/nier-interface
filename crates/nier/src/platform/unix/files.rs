pub use crate::platform::shared::FileId;
use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::SystemTime;

pub fn write_private(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(p)?;
    std::fs::set_permissions(p, Permissions::from_mode(0o600))?;
    file.write_all(bytes)
}

pub fn write_private_new(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(p)?;
    std::fs::set_permissions(p, Permissions::from_mode(0o600))?;
    file.write_all(bytes)
}

/// The mode applies to a file this call creates: one that was there keeps its own.
pub fn write_private_keeping_mode(p: &Path, bytes: &[u8]) -> io::Result<()> {
    OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(p)?.write_all(bytes)
}

pub fn restrict(p: &Path) -> io::Result<()> {
    std::fs::set_permissions(p, Permissions::from_mode(0o600))
}

pub fn create_private_dir(p: &Path) -> io::Result<()> {
    std::fs::create_dir_all(p)?;
    std::fs::set_permissions(p, Permissions::from_mode(0o700))
}

pub fn is_private(p: &Path) -> io::Result<bool> {
    Ok(std::fs::metadata(p)?.permissions().mode() & 0o077 == 0)
}

pub fn file_id(p: &Path) -> io::Result<FileId> {
    let meta = std::fs::metadata(p)?;
    Ok(FileId { volume: meta.dev(), file: meta.ino() })
}

pub fn space(p: &Path) -> io::Result<(u64, u64)> {
    let s = rustix::fs::statvfs(p)?;
    Ok((s.f_fsid, s.f_bavail.saturating_mul(s.f_frsize)))
}

pub fn allocated(_: &Path, m: &Metadata) -> (u64, Option<FileId>) {
    (m.blocks() * 512, (m.nlink() > 1).then(|| FileId { volume: m.dev(), file: m.ino() }))
}

pub fn is_script(p: &Path) -> bool {
    p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

pub fn set_executable(p: &Path) -> io::Result<()> {
    std::fs::set_permissions(p, Permissions::from_mode(0o755))
}

pub fn sync_file(p: &Path) -> io::Result<()> {
    File::open(p)?.sync_all()
}

pub fn sync_dir(p: &Path) -> io::Result<()> {
    File::open(p)?.sync_all()
}

pub fn set_dir_mtime(p: &Path, t: SystemTime) -> io::Result<()> {
    File::open(p)?.set_modified(t)
}

pub fn replace_dir_link(target: &Path, link: &Path) -> io::Result<()> {
    let mut fresh = link.as_os_str().to_owned();
    fresh.push(".new");
    let _ = std::fs::remove_file(&fresh);
    std::os::unix::fs::symlink(target, &fresh)?;
    std::fs::rename(&fresh, link)
}

/// Removes a symbolic link, never what it points to.
pub fn remove_link(p: &Path) -> io::Result<()> {
    std::fs::remove_file(p)
}

pub fn replace_exe(fresh: &Path, dest: &Path) -> io::Result<()> {
    std::fs::rename(fresh, dest)
}

pub fn exe_name(stem: &str) -> String {
    stem.to_string()
}

pub fn os_str(bytes: &[u8]) -> io::Result<Cow<'_, OsStr>> {
    Ok(Cow::Borrowed(OsStr::from_bytes(bytes)))
}
