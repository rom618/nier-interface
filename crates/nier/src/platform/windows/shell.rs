pub use crate::platform::shared::ScriptRun;
use super::handle;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::null;
use std::sync::OnceLock;
use tokio::process::Child;
use windows_sys::Win32::Foundation::{ERROR_NO_ASSOCIATION, HANDLE};
use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
use windows_sys::Win32::UI::Shell::{AssocIsDangerous, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

/// ERROR_CANCELLED, what the administrator prompt returns when the person says no.
pub const DISMISSED_CODE: i64 = 1223;
pub const DISMISSED_LINE: &str = "The Windows administrator prompt was refused";

/// Extensions whose "open" runs what the file holds.
const PROGRAMS: &[&str] = &[
    "appref-ms", "application", "bat", "cmd", "com", "cpl", "diagcab", "exe", "gadget", "hta", "inf", "jar", "js", "jse", "lnk", "msc", "msi", "msp", "mst", "pif", "pl", "ps1", "psm1", "py", "pyw", "pyz", "rb", "reg", "scf", "scr", "settingcontent-ms", "sh", "url", "vb", "vbe",
    "vbs", "website", "ws", "wsc", "wsf", "wsh",
];

static RUNNER: OnceLock<PathBuf> = OnceLock::new();

pub fn tar() -> Command {
    Command::new(system_root().join("System32").join("tar.exe"))
}

pub fn system_root() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAction {
    Open,
    /// A program or a script: its folder is shown with the file selected.
    Reveal,
    /// Windows' own "open with" chooser.
    Choose,
}

pub fn open_action(p: &Path) -> io::Result<OpenAction> {
    if p.is_dir() {
        return Ok(OpenAction::Open);
    }
    // A name without extension could be completed with one of a program beside it.
    let Some(extension) = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()) else { return Ok(OpenAction::Choose) };
    let listed = std::env::var("PATHEXT").unwrap_or_default().split(';').any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&extension));
    let dotted = handle::wide(OsStr::new(&format!(".{extension}")))?;
    // SAFETY: the name is NUL terminated.
    let dangerous = unsafe { AssocIsDangerous(dotted.as_ptr()) } != 0;
    Ok(if listed || dangerous || PROGRAMS.contains(&extension.as_str()) { OpenAction::Reveal } else { OpenAction::Open })
}

/// What `ShellExecuteExW` needs; `parameters` is empty for a document.
pub struct Execute<'a> {
    pub verb: &'a str,
    pub file: &'a Path,
    pub parameters: &'a OsStr,
    pub cwd: Option<&'a Path>,
    pub hidden: bool,
}

/// The new process, when Windows started one.
pub fn shell_execute(request: &Execute<'_>) -> io::Result<Option<OwnedHandle>> {
    let verb = handle::wide(OsStr::new(request.verb))?;
    let file = handle::wide(request.file.as_os_str())?;
    let parameters = handle::wide(request.parameters)?;
    let cwd = request.cwd.map(|d| handle::wide(d.as_os_str())).transpose()?;
    // SAFETY: the thread is initialised for the shell once or again, which both succeed.
    unsafe { CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
    // SAFETY: zero is a valid value of this plain structure.
    let mut info: SHELLEXECUTEINFOW = unsafe { zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ptr();
    info.lpDirectory = cwd.as_ref().map_or(null(), |c| c.as_ptr());
    info.nShow = if request.hidden { SW_HIDE } else { SW_SHOWNORMAL };
    // SAFETY: the structure carries its size and its strings are alive and NUL terminated.
    handle::check(unsafe { ShellExecuteExW(&mut info) })?;
    if info.hProcess.is_null() { Ok(None) } else { handle::owned(info.hProcess).map(Some) }
}


pub fn open_file(p: &Path) -> io::Result<()> {
    let action = open_action(p)?;
    let path = p.to_path_buf();
    let open = move || {
        let run = |verb| shell_execute(&Execute { verb, file: &path, parameters: OsStr::new(""), cwd: None, hidden: false }).map(drop);
        match action {
            // Through the shell, which hands the explorer none of the handles of this process.
            OpenAction::Reveal => {
                let mut select = OsString::from("/select,\"");
                select.push(&path);
                select.push("\"");
                shell_execute(&Execute { verb: "open", file: &system_root().join("explorer.exe"), parameters: &select, cwd: None, hidden: false }).map(drop)
            }
            OpenAction::Choose => run("openas"),
            _ => run("open").or_else(|e| if e.raw_os_error() == Some(ERROR_NO_ASSOCIATION as i32) { run("openas") } else { Err(e) }),
        }
    };
    std::thread::spawn(open).join().map_err(|_| io::Error::other("opening the file failed"))?
}

pub fn display_available() -> bool {
    true
}

pub fn elevation_available() -> bool {
    true
}

/// The `nier.exe` that runs scripts when this program is not it, as in tests.
pub fn use_runner(program: &Path) {
    let _ = RUNNER.set(program.to_path_buf());
}

/// The log as a script gets it. Git's shell cannot write through a handle that may only append.
pub fn open_log(path: &Path) -> io::Result<File> {
    let mut log = OpenOptions::new().write(true).open(path)?;
    log.seek(SeekFrom::End(0))?;
    Ok(log)
}

fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    // SAFETY: the handle is open and the buffer is of the length given.
    let length = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle() as HANDLE, buffer.as_mut_ptr(), buffer.len() as u32, 0) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(io::Error::last_os_error());
    }
    let full = PathBuf::from(OsString::from_wide(&buffer[..length]));
    Ok(dunce::simplified(&full).to_path_buf())
}

/// The arguments of `nier script-run` for a run. `pkexec` other than the default stands in for the prompt.
pub fn runner_arguments(run: &ScriptRun<'_>, log: &Path) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec!["script-run".into(), "--end".into(), run.end.into(), "--log".into(), log.into()];
    if run.sudo && run.pkexec == "pkexec" {
        arguments.push("--elevate".into());
    } else if run.sudo {
        arguments.extend(["--elevator".into(), run.pkexec.into()]);
    }
    arguments.extend(["--".into(), run.script.into()]);
    arguments
}

/// `nier script-run`, outside the job of the server so that it outlives it.
pub fn script(run: &ScriptRun<'_>) -> io::Result<Child> {
    let runner = match RUNNER.get() {
        Some(runner) => runner.clone(),
        None => std::env::current_exe()?,
    };
    let mut command = tokio::process::Command::new(runner);
    let path = final_path(run.log)?;
    let log = open_log(&path)?;
    command.args(runner_arguments(run, &path));
    if let Some(dir) = run.cwd.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    command.stdin(Stdio::null()).stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log));
    let flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
    match command.creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB).spawn() {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            tracing::warn!("this job does not let a script leave it: the script ends when the job does");
            command.creation_flags(flags).spawn()
        }
        started => started,
    }
}
