use super::handle;
use super::proc::start_time;
use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr::null_mut;
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0};
use windows_sys::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

/// A console program started with this gets a console of its own that shows no window.
pub use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub fn default_bin() -> String {
    std::env::current_exe().map_or_else(|_| "nier.exe".into(), |exe| exe.to_string_lossy().into_owned())
}

pub fn command(bin: &str, args: &[&str]) -> Command {
    let mut command = Command::new(bin);
    command.arg("service").args(args);
    command
}

/// The environment the user would get by logging in now.
pub fn user_environment() -> io::Result<Vec<(OsString, OsString)>> {
    let mut token = null_mut();
    // SAFETY: `token` is a valid place for the new handle.
    handle::check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut token) })?;
    let token = handle::owned(token)?;
    let mut block: *mut c_void = null_mut();
    // SAFETY: `block` is a valid place; the token is open with the rights asked for.
    handle::check(unsafe { CreateEnvironmentBlock(&mut block, handle::raw(&token), 0) })?;
    let mut out = Vec::new();
    let mut at = block.cast::<u16>().cast_const();
    loop {
        // SAFETY: the block is a list of NUL terminated strings ended by an empty one.
        let len = (0..).take_while(|i| unsafe { *at.add(*i) } != 0).count();
        if len == 0 {
            break;
        }
        // SAFETY: `len` units before the NUL are initialised.
        let entry = unsafe { std::slice::from_raw_parts(at, len) };
        // Names starting with '=' are the current folders of the drives, not variables.
        if let Some(eq) = entry.iter().position(|c| *c == u16::from(b'=')).filter(|eq| *eq > 0) {
            out.push((OsString::from_wide(&entry[..eq]), OsString::from_wide(&entry[eq + 1..])));
        }
        // SAFETY: the next string starts after the NUL.
        at = unsafe { at.add(len + 1) };
    }
    // SAFETY: the block came from CreateEnvironmentBlock and is freed once.
    unsafe { DestroyEnvironmentBlock(block) };
    Ok(out)
}

/// Rust passes every inheritable handle to a child: without this a detached process keeps the pipes of our caller open.
fn keep_std_handles() {
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: asking for a standard handle has no precondition; a missing one makes the next call fail harmlessly.
        unsafe { SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Starts a program that lives on its own: no console, and out of the caller's job when the job allows it.
pub fn spawn_detached(program: &Path) -> io::Result<()> {
    keep_std_handles();
    let start = |flags: u32| Command::new(program).creation_flags(flags).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    match start(flags | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            tracing::warn!("the job of this process forbids leaving it: {} stays inside", program.display());
            start(flags).map(drop)
        }
        started => started.map(drop),
    }
}

/// Ends the process `pid` only if it is the one that started at `started`; true when it was ended.
pub fn end_process(pid: u32, started: u64, wait: Duration) -> io::Result<bool> {
    let access = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: no pointer is passed; a failure returns null. A failure means no such process for us.
    let Ok(process) = handle::owned(unsafe { OpenProcess(access, 0, pid) }) else { return Ok(false) };
    // While this handle is open the PID cannot be given to another process.
    if start_time(pid) != Some(started) {
        return Ok(false);
    }
    // SAFETY: the handle is open with the right to terminate.
    let asked = handle::check(unsafe { TerminateProcess(handle::raw(&process), 1) });
    let millis = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: the handle is open with the right to wait on it.
    if unsafe { WaitForSingleObject(handle::raw(&process), millis) } != WAIT_OBJECT_0 {
        // A process already ending refuses to be terminated: only one that stays is a failure.
        asked?;
        return Err(io::Error::other(format!("process {pid} did not end")));
    }
    Ok(true)
}
