use super::super::handle;
use super::super::security::Sid;
use super::conpty;
use super::process::{self, Start};
use crate::platform::term_wire::{MAX_LINE, Request, Response, decode, encode};
use crate::platform::{dirs, files};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::mem::zeroed;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_PIPE_BUSY, HANDLE, WAIT_TIMEOUT};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, SECURITY_IDENTIFICATION, WriteFile};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};

/// The build this program and its host are from.
pub const BUILD: &str = env!("NIER_BUILD_ID");

const BUSY_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);
/// Longest whole exchange: above what the host itself allows (10 s to read, 10 s to write, 5 s to close).
const EXCHANGE_LIMIT: Duration = Duration::from_secs(30);

/// One host per user. `NIER_TERM_HOST` picks another one, for tests.
pub fn host_suffix() -> io::Result<String> {
    if let Ok(name) = std::env::var("NIER_TERM_HOST") {
        return Ok(name);
    }
    let digest = hex::encode(Sha256::digest(Sid::current()?.text()?.as_bytes()));
    Ok(digest.chars().take(16).collect())
}

pub fn pipe_name(suffix: &str) -> String {
    format!(r"\\.\pipe\nier-term-{suffix}")
}

/// Fails with `NotFound` when no host listens.
pub fn call(request: &Request) -> io::Result<Response> {
    call_at(&host_suffix()?, request)
}

/// The pipe, each read and write of which is over by `deadline`.
struct Bounded {
    pipe: File,
    deadline: Instant,
}

impl Bounded {
    /// `start` begins one overlapped read or write, whose buffer is free again when this returns.
    fn finish(&self, start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32) -> io::Result<usize> {
        let pipe = self.pipe.as_raw_handle();
        // SAFETY: zero is a valid value of this plain structure.
        let mut pending: OVERLAPPED = unsafe { zeroed() };
        if start(pipe, &mut pending) == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(e);
            }
        }
        let left = self.deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
        let mut done = 0;
        // SAFETY: the handle is open and `pending` is the call just started on it.
        if unsafe { GetOverlappedResultEx(pipe, &pending, &mut done, left, 0) } != 0 {
            return Ok(done as usize);
        }
        let e = io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(code) if code == WAIT_TIMEOUT as i32 || code == ERROR_IO_INCOMPLETE as i32) {
            return Err(e);
        }
        // The buffer stays in use until the cancelled call is over: wait for that.
        // SAFETY: as above.
        unsafe {
            CancelIoEx(pipe, &pending);
            GetOverlappedResult(pipe, &pending, &mut done, 1);
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "the terminal host does not answer"))
    }
}

impl Read for Bounded {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        // SAFETY: the buffer holds `length` bytes and outlives the call, which `finish` sees to its end.
        match self.finish(|pipe, pending| unsafe { ReadFile(pipe, buffer.as_mut_ptr(), length, std::ptr::null_mut(), pending) }) {
            Err(e) if e.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
            read => read,
        }
    }
}

impl Write for Bounded {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        // SAFETY: as for the read.
        self.finish(|pipe, pending| unsafe { WriteFile(pipe, buffer.as_ptr(), length, std::ptr::null_mut(), pending) })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn connect(name: &str, limit: Instant) -> io::Result<File> {
    let deadline = limit.min(Instant::now() + BUSY_WAIT);
    loop {
        // The server learns who calls, and cannot act as the caller.
        match OpenOptions::new().read(true).write(true).custom_flags(FILE_FLAG_OVERLAPPED).security_qos_flags(SECURITY_IDENTIFICATION).open(name) {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < deadline => std::thread::sleep(POLL),
            opened => return opened,
        }
    }
}

/// Any user can create a pipe of this name first: what is sent goes to a process of this user only.
fn check_server(pipe: &File) -> io::Result<()> {
    let mut pid = 0;
    // SAFETY: the handle is an open pipe and `pid` is a valid place.
    handle::check(unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) })?;
    if !process::same_user(&process::open(pid)?)? {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the terminal host pipe is served by another user"));
    }
    Ok(())
}

pub fn call_at(suffix: &str, request: &Request) -> io::Result<Response> {
    call_within(suffix, request, EXCHANGE_LIMIT)
}

/// Fails with `TimedOut` when the whole exchange is not over within `limit`.
pub fn call_within(suffix: &str, request: &Request, limit: Duration) -> io::Result<Response> {
    let deadline = Instant::now() + limit;
    let pipe = connect(&pipe_name(suffix), deadline)?;
    check_server(&pipe)?;
    let mut pipe = Bounded { pipe, deadline };
    pipe.write_all(&encode(request)?)?;
    let mut line = Vec::new();
    BufReader::new(pipe.take(MAX_LINE as u64 + 1)).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the terminal host closed without answering"));
    }
    decode(&line)
}

/// Stops a host of another build that holds no session, so that the next one started is of this build.
pub fn retire_other_build(suffix: &str, build: &str) -> io::Result<()> {
    let info = match call_at(suffix, &Request::Info) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        answer => answer?,
    };
    // A session opened meanwhile makes the host refuse: it then stays.
    if info.build.as_deref() == Some(build) || info.sessions != Some(0) || !call_at(suffix, &Request::Shutdown)?.ok {
        return Ok(());
    }
    let deadline = Instant::now() + BUSY_WAIT;
    while !call_at(suffix, &Request::Info).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        if Instant::now() >= deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the previous terminal host does not stop"));
        }
        std::thread::sleep(POLL);
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> bool {
    let stamp = |p: &Path| std::fs::metadata(p).and_then(|m| Ok((m.len(), m.modified()?))).ok();
    stamp(a).is_some_and(|s| Some(s) == stamp(b))
}

/// A copy that a running host does not block.
fn install(source: &Path, dest: &Path) -> io::Result<()> {
    static COPIES: AtomicU32 = AtomicU32::new(0);
    if same_file(source, dest) {
        return Ok(());
    }
    let mut fresh = dest.as_os_str().to_owned();
    fresh.push(format!(".new-{}-{}", std::process::id(), COPIES.fetch_add(1, Ordering::Relaxed)));
    let fresh = PathBuf::from(fresh);
    std::fs::copy(source, &fresh)?;
    files::replace_exe(&fresh, dest).or_else(|e| {
        let _ = std::fs::remove_file(&fresh);
        // Another starter installed the same file first.
        if same_file(source, dest) { Ok(()) } else { Err(e) }
    })
}

/// Starts the host without waiting for it.
pub fn start() -> io::Result<()> {
    start_from(&std::env::current_exe()?, &host_suffix()?)
}

/// The host runs from its own copy of `program` and of the console files next to it, which no update touches.
pub fn start_from(program: &Path, suffix: &str) -> io::Result<()> {
    let home = dirs::home_opt().ok_or_else(|| io::Error::other("USERPROFILE is not set"))?;
    let dir = [".local", "lib", "nier", "host", BUILD].iter().fold(home, |dir, part| dir.join(part));
    std::fs::create_dir_all(&dir)?;
    let copy = dir.join(files::exe_name("nier"));
    install(program, &copy)?;
    for name in [conpty::LIBRARY, conpty::SERVER] {
        let shipped = program.with_file_name(name);
        if shipped.is_file() {
            install(&shipped, &dir.join(name))?;
        }
    }
    spawn(&copy, &dir, suffix)
}

/// The host gets the environment of the user, not that of the server and its secrets.
fn spawn(program: &Path, dir: &Path, suffix: &str) -> io::Result<()> {
    let extra = [("NIER_TERM_HOST".to_string(), suffix.to_string())];
    let environment = process::environment_block(process::user_environment()?, &extra)?;
    let program = program.to_str().ok_or_else(|| io::Error::other("the path of the terminal host is not Unicode"))?;
    let create = |flags| {
        let command_line = process::command_line(&[program.to_string(), "term-host".to_string()])?;
        process::create(Start { command_line, environment: &environment, cwd: Some(dir), flags, attributes: None }).map(drop)
    };
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    match create(flags | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            tracing::warn!("this job does not let the terminal host leave it: the host ends when the job does");
            create(flags)
        }
        made => made,
    }
}
