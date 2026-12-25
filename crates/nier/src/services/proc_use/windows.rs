use super::{Holder, Holders, How, is_cargo_family};
use crate::platform::proc;
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, GENERIC_READ, HANDLE, STATUS_INFO_LENGTH_MISMATCH};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA};

const UNNAMED: &str = "another program";
const REFUSED: &str = "Windows refused the check";

/// This process and those that started it: a cargo among them waits for Nier to end, it builds nothing.
fn own_chain(all: &[proc::Entry]) -> HashSet<u32> {
    let mut child = std::process::id();
    let mut chain = HashSet::from([child]);
    while let Some(parent) = all.iter().find(|p| p.pid == child).map(|p| p.parent) {
        // A parent that ended leaves its number to a younger process.
        let (Some(older), Some(younger)) = (proc::start_time(parent), proc::start_time(child)) else { break };
        if older > younger || !chain.insert(parent) {
            break;
        }
        child = parent;
    }
    chain
}

/// Windows does not tell where a cargo process writes, so any of them keeps every folder.
fn building(all: &[proc::Entry]) -> Option<Holder> {
    let own = own_chain(all);
    let found = all.iter().find(|p| is_cargo_family(&p.comm.to_ascii_lowercase()) && !own.contains(&p.pid))?;
    Some(Holder { pid: found.pid, comm: found.comm.clone(), how: How::Running })
}

fn open(path: &Path, access: u32, share: u32) -> io::Result<File> {
    let flags = FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT;
    OpenOptions::new().access_mode(access).share_mode(share).custom_flags(flags).open(path)
}

fn alone(path: &Path, access: u32) -> io::Result<()> {
    open(path, access, 0).map(drop)
}

fn how_of(path: &Path) -> How {
    let program = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("dll"));
    if program { How::Exe } else { How::OpenFile }
}

struct Refusal {
    path: PathBuf,
    error: io::Error,
}

/// Opens the folder and all it holds with no sharing, one at a time, and returns the read-only files.
/// A link is opened itself and never followed. Write access is refused for a program that runs; a
/// read-only file refuses it in any case, so the users of those are asked for.
fn walk(root: &Path) -> Result<Vec<PathBuf>, Refusal> {
    let refused = |path: &Path, error: io::Error| Refusal { path: path.to_path_buf(), error };
    let mut folders = vec![root.to_path_buf()];
    let mut locked = Vec::new();
    while let Some(folder) = folders.pop() {
        alone(&folder, GENERIC_READ).map_err(|e| refused(&folder, e))?;
        for entry in std::fs::read_dir(&folder).map_err(|e| refused(&folder, e))? {
            let (path, meta) = entry.and_then(|e| Ok((e.path(), e.metadata()?))).map_err(|e| refused(&folder, e))?;
            if meta.is_dir() {
                folders.push(path);
                continue;
            }
            let readonly = !meta.is_symlink() && meta.permissions().readonly();
            let write = if meta.is_symlink() || readonly { 0 } else { FILE_WRITE_DATA };
            alone(&path, GENERIC_READ | write).map_err(|e| refused(&path, e))?;
            if readonly {
                locked.push(path);
            }
        }
    }
    Ok(locked)
}

// What the Restart Manager asks; the manager itself refuses a path above 260 characters.
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationFile(file: HANDLE, status_block: *mut [usize; 2], information: *mut c_void, length: u32, class: i32) -> i32;
}

const PROCESS_IDS_USING_FILE: i32 = 47;

/// The processes that have a file or folder open, run it, or map it; reading only the attributes disturbs none.
fn users_of(path: &Path) -> io::Result<Vec<u32>> {
    let file = open(path, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)?;
    // A count, then one number per process, each in a place of its own.
    let mut list = vec![0usize; 64];
    loop {
        let mut status_block = [0usize; 2];
        let length = size_of_val(list.as_slice()) as u32;
        // SAFETY: the handle is open and `list` holds `length` writable bytes.
        let status = unsafe { NtQueryInformationFile(file.as_raw_handle(), &mut status_block, list.as_mut_ptr().cast(), length, PROCESS_IDS_USING_FILE) };
        if status == STATUS_INFO_LENGTH_MISMATCH && list.len() < 1 << 16 {
            list.resize(list.len() * 2, 0);
            continue;
        }
        if status < 0 {
            return Err(io::Error::other(format!("cannot list the users of a file, status {status:#x}")));
        }
        let count = list[0] as u32 as usize;
        return Ok(list.iter().skip(1).take(count).map(|pid| *pid as u32).collect());
    }
}

fn named(all: &[proc::Entry], pid: u32, how: How) -> Holder {
    let comm = all.iter().find(|p| p.pid == pid).map_or_else(|| UNNAMED.to_string(), |p| p.comm.clone());
    Holder { pid, comm, how }
}

fn unnamed(comm: &str, how: How) -> Holder {
    Holder { pid: 0, comm: comm.into(), how }
}

fn kept_unchecked(path: &Path, error: &io::Error, how: How) -> Holder {
    tracing::warn!(path = %path.display(), %error, "folder kept: it could not be checked");
    unnamed(REFUSED, how)
}

/// Who uses one of the read-only files.
fn user_of_locked(all: &[proc::Entry], locked: &[PathBuf]) -> Option<Holder> {
    locked.iter().find_map(|path| match users_of(path) {
        Ok(pids) => pids.first().map(|pid| named(all, *pid, how_of(path))),
        Err(e) => Some(kept_unchecked(path, &e, how_of(path))),
    })
}

fn holder_of(all: &[proc::Entry], root: &Path) -> Option<Holder> {
    let Refusal { path, error } = match walk(root) {
        Ok(locked) => return user_of_locked(all, &locked),
        Err(refusal) => refusal,
    };
    let how = how_of(&path);
    let shared = error.raw_os_error().is_some_and(|c| c == ERROR_SHARING_VIOLATION as i32 || c == ERROR_LOCK_VIOLATION as i32);
    Some(match users_of(&path).ok().and_then(|pids| pids.first().copied()) {
        Some(pid) => named(all, pid, how),
        None if shared => unnamed(UNNAMED, how),
        None => kept_unchecked(&path, &error, how),
    })
}

/// Windows does not list what a process uses: it is proven by opening, and every doubt keeps the folder.
pub fn holders(_: &Path, _: &Path, paths: &[PathBuf]) -> io::Result<Holders> {
    let all = proc::all()?;
    let building = building(&all);
    let mut out = Holders::default();
    for path in paths {
        if let Some(holder) = building.clone().or_else(|| holder_of(&all, path)) {
            out.held.insert(path.clone(), holder);
        }
    }
    Ok(out)
}

