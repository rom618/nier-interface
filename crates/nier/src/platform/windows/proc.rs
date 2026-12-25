pub use crate::platform::shared::Proc;
use super::handle;
use super::security::Sid;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::OwnedHandle;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, FILETIME, WAIT_TIMEOUT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject};

fn open(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: no pointer is passed; a failure returns null.
    handle::owned(unsafe { OpenProcess(access, 0, pid) })
}

pub struct Entry {
    pub pid: u32,
    pub parent: u32,
    pub comm: String,
}

/// Every process of the machine, of any user.
pub fn all() -> io::Result<Vec<Entry>> {
    // SAFETY: no pointer is passed.
    let snapshot = handle::owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    // SAFETY: zero is a valid value of this plain structure.
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: `entry` is writable and carries its size.
    handle::check(unsafe { Process32FirstW(handle::raw(&snapshot), &mut entry) })?;
    let mut out = Vec::new();
    loop {
        let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
        out.push(Entry { pid: entry.th32ProcessID, parent: entry.th32ParentProcessID, comm: comm_of(&String::from_utf16_lossy(&entry.szExeFile[..len])) });
        // SAFETY: as for the first entry.
        if unsafe { Process32NextW(handle::raw(&snapshot), &mut entry) } == 0 {
            break;
        }
    }
    let end = io::Error::last_os_error();
    if end.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
        return Err(end);
    }
    Ok(out)
}

fn user_of(pid: u32) -> io::Result<Sid> {
    Sid::of_process(handle::raw(&open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?))
}

fn comm_of(program: &str) -> String {
    let path = Path::new(program);
    let stem = path.extension().filter(|e| e.eq_ignore_ascii_case("exe")).and_then(|_| path.file_stem());
    stem.map_or_else(|| program.to_string(), |s| s.to_string_lossy().into_owned())
}

/// The processes of this user; one that refuses to say its user is not ours to see.
pub fn list_own() -> Vec<Proc> {
    let (me, all) = match Sid::current().and_then(|me| all().map(|all| (me, all))) {
        Ok(found) => found,
        Err(e) => {
            tracing::warn!(error = %e, "cannot list the processes");
            return Vec::new();
        }
    };
    all.into_iter().filter(|p| user_of(p.pid).is_ok_and(|user| user == me)).map(|p| Proc { pid: p.pid, comm: p.comm, cwd: PathBuf::new() }).collect()
}

pub fn start_time(pid: u32) -> Option<u64> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE).ok()?;
    // SAFETY: the handle is open with the right to wait on it.
    if unsafe { WaitForSingleObject(handle::raw(&process), 0) } != WAIT_TIMEOUT {
        return None;
    }
    // SAFETY: zero is a valid value of these plain structures.
    let [mut created, mut exited, mut kernel, mut user]: [FILETIME; 4] = unsafe { zeroed() };
    // SAFETY: the four outputs are valid places.
    handle::check(unsafe { GetProcessTimes(handle::raw(&process), &mut created, &mut exited, &mut kernel, &mut user) }).ok()?;
    Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

/// Unlike Linux, pipes and sockets count with the disk.
pub fn bytes_read() -> Option<u64> {
    // SAFETY: zero is a valid value of this plain structure.
    let mut counters: IO_COUNTERS = unsafe { zeroed() };
    // SAFETY: the pseudo handle is valid and `counters` is a valid place.
    handle::check(unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut counters) }).ok()?;
    Some(counters.ReadTransferCount + counters.WriteTransferCount)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_listed_alive_and_a_finished_one_has_no_start_time() {
        let me = std::process::id();
        let mine = list_own().into_iter().find(|p| p.pid == me).unwrap();
        assert!(!mine.comm.to_ascii_lowercase().ends_with(".exe"));
        assert!(start_time(me).is_some());
        let mut child = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        child.wait().unwrap();
        assert_eq!(start_time(child.id()), None);
        assert!(bytes_read().is_some());
    }

    #[test]
    fn the_program_name_loses_only_its_exe_ending() {
        assert_eq!(comm_of("claude.exe"), "claude");
        assert_eq!(comm_of("Cargo.EXE"), "Cargo");
        assert_eq!(comm_of("cargo-nextest"), "cargo-nextest");
    }
}
