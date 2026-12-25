pub use crate::platform::shared::FileId;
use super::handle;
use super::security::{Descriptor, only_private};
use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::mem::zeroed;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_CREATION_DISPOSITION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, GetDiskFreeSpaceExW,
    GetFileInformationByHandle, OPEN_ALWAYS, WRITE_DAC,
};

/// Hard links are looked for only above this size: opening every file to read its identity is slow.
const COUNT_LINKS_ABOVE: u64 = 1024 * 1024;
const SCRIPT_EXTENSIONS: [&str; 5] = ["py", "sh", "ps1", "cmd", "exe"];
/// Replaced programs that may still be running, tried one after the other.
const ASIDE_NAMES: u32 = 1000;
/// A scanner holds a program or folder just written for a moment.
const RENAME_WAIT: Duration = Duration::from_secs(10);

/// The access list of `descriptor` applies only if this call creates the file.
fn create_with(p: &Path, descriptor: &Descriptor, access: u32, disposition: FILE_CREATION_DISPOSITION) -> io::Result<File> {
    let wide = handle::wide_path(p)?;
    let attributes = descriptor.attributes();
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    // SAFETY: the name is NUL terminated and `attributes` borrows a live descriptor.
    let file = unsafe { CreateFileW(wide.as_ptr(), access, share, &attributes, disposition, FILE_ATTRIBUTE_NORMAL, null_mut()) };
    Ok(File::from(handle::owned(file)?))
}

pub fn write_private(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let descriptor = Descriptor::private(false)?;
    let mut file = create_with(p, &descriptor, GENERIC_WRITE | WRITE_DAC, OPEN_ALWAYS)?;
    // A file that was already there keeps its old list until this line: restrict before writing.
    descriptor.apply_to_file(&file)?;
    file.set_len(0)?;
    file.write_all(bytes)
}

pub fn write_private_new(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let descriptor = Descriptor::private(false)?;
    create_with(p, &descriptor, GENERIC_WRITE, CREATE_NEW)?.write_all(bytes)
}

pub fn write_private_keeping_mode(p: &Path, bytes: &[u8]) -> io::Result<()> {
    write_private(p, bytes)
}

pub fn create_private_dir(p: &Path) -> io::Result<()> {
    if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let descriptor = Descriptor::private(true)?;
    let wide = handle::wide_path(p)?;
    let attributes = descriptor.attributes();
    // SAFETY: the name is NUL terminated and `attributes` borrows a live descriptor.
    match handle::check(unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) }) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && p.is_dir() => descriptor.apply_to_path(p),
        made => made,
    }
}

pub fn restrict(p: &Path) -> io::Result<()> {
    Descriptor::private(std::fs::metadata(p)?.is_dir())?.apply_to_path(p)
}

pub fn is_private(p: &Path) -> io::Result<bool> {
    only_private(p)
}

/// Opens for the attributes only, which no sharing rule of another program can refuse.
fn information(p: &Path, flags: u32) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let file = OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | flags).open(p)?;
    // SAFETY: zero is a valid value of this plain structure.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
    // SAFETY: the handle is open and `info` is a valid place.
    handle::check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    Ok(info)
}

fn identity(info: &BY_HANDLE_FILE_INFORMATION) -> FileId {
    FileId { volume: u64::from(info.dwVolumeSerialNumber), file: u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow) }
}

pub fn file_id(p: &Path) -> io::Result<FileId> {
    information(p, 0).map(|info| identity(&info))
}

pub fn space(p: &Path) -> io::Result<(u64, u64)> {
    let dir = if std::fs::metadata(p)?.is_dir() { p } else { p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")) };
    // A network share is accepted only with its trailing separator.
    let wide = handle::wide_path(&dir.join(""))?;
    let mut free = 0u64;
    // SAFETY: the name is NUL terminated; the two other outputs are not asked for.
    handle::check(unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, null_mut(), null_mut()) })?;
    Ok((file_id(p)?.volume, free))
}

/// A file whose links cannot be read counts as not shared: it can be counted twice, never missed.
pub fn allocated(p: &Path, m: &Metadata) -> (u64, Option<FileId>) {
    let large = m.is_file() && m.len() > COUNT_LINKS_ABOVE;
    let info = large.then(|| information(p, FILE_FLAG_OPEN_REPARSE_POINT).ok()).flatten();
    (m.len(), info.filter(|i| i.nNumberOfLinks > 1).map(|i| identity(&i)))
}

pub fn is_script(p: &Path) -> bool {
    p.metadata().is_ok_and(|m| m.is_file()) && p.extension().is_some_and(|e| SCRIPT_EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub fn set_executable(_: &Path) -> io::Result<()> {
    Ok(())
}

pub fn sync_file(p: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(p)?.sync_all()
}

/// NTFS journals renames, and a folder cannot be flushed.
pub fn sync_dir(_: &Path) -> io::Result<()> {
    Ok(())
}

pub fn set_dir_mtime(p: &Path, t: SystemTime) -> io::Result<()> {
    OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(p)?.set_modified(t)
}

fn suffixed(p: &Path, suffix: &str) -> PathBuf {
    let mut name = p.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Removes the link only, never what it points to; a real folder is refused.
fn remove_junction(p: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_dir(p),
        Ok(_) => Err(io::Error::other(format!("{} is not a directory link", p.display()))),
    }
}

/// Removes a link, never what it points to: a junction or a link to a folder is removed as a folder.
pub fn remove_link(p: &Path) -> io::Result<()> {
    use std::os::windows::fs::FileTypeExt;
    if std::fs::symlink_metadata(p)?.file_type().is_symlink_dir() { std::fs::remove_dir(p) } else { std::fs::remove_file(p) }
}

/// Between the removal and the rename only `<link>.new` exists.
pub fn replace_dir_link(target: &Path, link: &Path) -> io::Result<()> {
    let target = std::path::absolute(link.parent().map_or_else(|| target.to_path_buf(), |dir| dir.join(target)))?;
    let fresh = suffixed(link, ".new");
    remove_junction(&fresh)?;
    if let Err(e) = junction::create(&target, &fresh) {
        // The folder `create` made before it failed.
        let _ = std::fs::remove_dir(&fresh);
        return Err(e);
    }
    remove_junction(link)?;
    std::fs::rename(&fresh, link)
}

/// Deletes the programs set aside earlier; one that still runs refuses and stays for the next time.
fn remove_asides(dest: &Path) {
    let (Some(dir), Some(name)) = (dest.parent(), dest.file_name()) else { return };
    let prefix = format!("{}.old-", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn free_aside(dest: &Path) -> io::Result<PathBuf> {
    (0..ASIDE_NAMES)
        .map(|n| suffixed(dest, &format!(".old-{n}")))
        .find(|p| std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == io::ErrorKind::NotFound))
        .ok_or_else(|| io::Error::other(format!("no free name to set {} aside", dest.display())))
}

pub fn rename_retrying(from: &Path, to: &Path) -> io::Result<()> {
    let deadline = Instant::now() + RENAME_WAIT;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if matches!(e.raw_os_error().map(|c| c as u32), Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(io::Error::new(e.kind(), format!("cannot rename {} to {}: {e}", from.display(), to.display()))),
        }
    }
}

/// A running program cannot be overwritten, but it can be renamed.
pub fn replace_exe(fresh: &Path, dest: &Path) -> io::Result<()> {
    remove_asides(dest);
    if !dest.is_file() {
        return rename_retrying(fresh, dest);
    }
    if std::fs::rename(fresh, dest).is_ok() {
        return Ok(());
    }
    let aside = free_aside(dest)?;
    rename_retrying(dest, &aside)?;
    match rename_retrying(fresh, dest) {
        Ok(()) => Ok(()),
        Err(e) => std::fs::rename(&aside, dest).and(Err(e)),
    }
}

pub fn exe_name(stem: &str) -> String {
    format!("{stem}.exe")
}

/// File names reach Nier as UTF-8 bytes (git output).
pub fn os_str(bytes: &[u8]) -> io::Result<Cow<'_, OsStr>> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(Cow::Borrowed(OsStr::new(text))),
        Err(e) => Err(io::Error::new(io::ErrorKind::InvalidData, e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn private_files_are_created_restricted_and_a_new_one_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        write_private_new(&path, b"first").unwrap();
        assert!(is_private(&path).unwrap());
        assert_eq!(write_private_new(&path, b"second").unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(read(&path), "first");
        write_private(&path, b"2").unwrap();
        assert_eq!(read(&path), "2");
        assert!(is_private(&path).unwrap());
        let inner = dir.path().join("a/b");
        create_private_dir(&inner).unwrap();
        create_private_dir(&inner).unwrap();
        assert!(is_private(&inner).unwrap());
        restrict(&path).unwrap();
        assert!(is_private(&path).unwrap());
    }

    #[test]
    fn identity_space_and_times_of_files_and_folders() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, vec![0u8; 2 * COUNT_LINKS_ABOVE as usize]).unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        assert_eq!(file_id(&a).unwrap(), file_id(&b).unwrap());
        assert_ne!(file_id(&a).unwrap(), file_id(dir.path()).unwrap());
        let (bytes, shared) = allocated(&a, &a.symlink_metadata().unwrap());
        assert_eq!((bytes, shared), (2 * COUNT_LINKS_ABOVE, Some(file_id(&a).unwrap())));
        let (volume, free) = space(&a).unwrap();
        assert_eq!((volume, free > 0), (file_id(dir.path()).unwrap().volume, true));
        let then = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        set_dir_mtime(dir.path(), then).unwrap();
        assert_eq!(std::fs::metadata(dir.path()).unwrap().modified().unwrap(), then);
        sync_file(&a).unwrap();
    }

    #[test]
    fn a_directory_link_is_switched_without_touching_what_it_pointed_to() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["one", "two"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
            std::fs::write(dir.path().join(name).join("v"), name).unwrap();
        }
        let link = dir.path().join("current");
        replace_dir_link(&dir.path().join("one"), &link).unwrap();
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        replace_dir_link(Path::new("two"), &link).unwrap();
        assert_eq!(read(&link.join("v")), "two");
        assert_eq!(read(&dir.path().join("one/v")), "one");
        assert!(replace_dir_link(&dir.path().join("one"), &dir.path().join("two")).is_err());
    }

    #[test]
    fn a_program_is_replaced_and_only_scripts_count_as_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let (dest, fresh) = (dir.path().join(exe_name("nier")), dir.path().join("fresh.tmp"));
        std::fs::write(&dest, "old").unwrap();
        std::fs::write(&fresh, "new").unwrap();
        replace_exe(&fresh, &dest).unwrap();
        assert_eq!(read(&dest), "new");
        assert!(is_script(&dest) && !fresh.exists() && !is_script(dir.path()));
        assert!(os_str(b"caf\xc3\xa9").is_ok() && os_str(b"caf\xe9").is_err());
    }

    #[test]
    fn a_rename_waits_for_the_file_to_be_let_go_then_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::write(&from, "x").unwrap();
        // No sharing at all: what a scanner does to a program just written.
        let held = OpenOptions::new().read(true).share_mode(0).open(&from).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            drop(held);
        });
        let started = Instant::now();
        rename_retrying(&from, &to).unwrap();
        assert!(started.elapsed() >= Duration::from_millis(900));
        release.join().unwrap();
        let _held = OpenOptions::new().read(true).share_mode(0).open(&to).unwrap();
        let started = Instant::now();
        let error = rename_retrying(&to, &from).unwrap_err().to_string();
        assert!(started.elapsed() >= RENAME_WAIT && error.contains(&to.display().to_string()), "{error}");
    }

    #[test]
    fn a_program_that_is_running_is_replaced_and_keeps_running() {
        let dir = tempfile::tempdir().unwrap();
        let (dest, fresh) = (dir.path().join(exe_name("nier")), dir.path().join("fresh.tmp"));
        std::fs::copy(std::env::var_os("ComSpec").unwrap(), &dest).unwrap();
        std::fs::write(&fresh, "new").unwrap();
        let mut running = std::process::Command::new(&dest).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let replaced = replace_exe(&fresh, &dest);
        let alive = running.try_wait().unwrap().is_none();
        running.kill().unwrap();
        running.wait().unwrap();
        replaced.unwrap();
        assert!(alive);
        assert_eq!(read(&dest), "new");
    }
}
