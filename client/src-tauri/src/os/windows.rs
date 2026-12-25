use std::ffi::OsString;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

const AFTER: &str = "--after";
const AFTER_WAIT_MS: u32 = 10_000;

pub fn home() -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()).ok_or("USERPROFILE is not set")?;
    Ok(PathBuf::from(home))
}

pub fn state_dir() -> Result<PathBuf, String> {
    Ok(home()?.join(".local").join("state"))
}

pub fn config_dir() -> Option<PathBuf> {
    Some(home().ok()?.join(".config"))
}

static RUNNING: OnceLock<Result<(u64, u64), String>> = OnceLock::new();

// The single-instance plugin would hand a relaunched client back to the old window: wait for it to exit first.
pub fn startup() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == AFTER) {
        if let Some(pid) = args.next().and_then(|p| p.to_str()?.parse().ok()) {
            wait_for_exit(pid);
        }
    }
    let _ = running_file_id();
}

fn wait_for_exit(pid: u32) {
    // SAFETY: the handle is checked before use and closed once.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !process.is_null() {
            WaitForSingleObject(process, AFTER_WAIT_MS);
            CloseHandle(process);
        }
    }
}

// canonical, so that it compares equal to the canonical installed path
pub fn running_exe() -> Result<PathBuf, String> {
    std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| format!("cannot find the running program: {e}"))
}

pub fn file_id(path: &Path) -> std::io::Result<(u64, u64)> {
    let file = std::fs::File::open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open and `info` is a writable structure of the expected type.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((u64::from(info.dwVolumeSerialNumber), u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)))
}

// read once at start: after an update the same path holds another file
pub fn running_file_id() -> Result<(u64, u64), String> {
    RUNNING.get_or_init(|| running_exe().and_then(|p| file_id(&p).map_err(|e| format!("cannot stat {}: {e}", p.display())))).clone()
}

pub fn installed_bin() -> Result<PathBuf, String> {
    Ok(home()?.join(".local").join("lib").join("nier").join("nier-client.exe"))
}

fn relaunch_args(pid: u32, args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut args: Vec<OsString> = args.into_iter().collect();
    if args.first().is_some_and(|a| a == AFTER) {
        args.drain(..args.len().min(2));
    }
    [AFTER.into(), pid.to_string().into()].into_iter().chain(args).collect()
}

pub fn relaunch(exe: &Path) -> Result<(), String> {
    std::process::Command::new(exe)
        .args(relaunch_args(std::process::id(), std::env::args_os().skip(1)))
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::relaunch_args;

    #[test]
    fn a_relaunch_names_this_process_once() {
        assert_eq!(relaunch_args(7, ["--x".into()]), ["--after", "7", "--x"]);
        assert_eq!(relaunch_args(8, ["--after".into(), "7".into(), "--x".into()]), ["--after", "8", "--x"]);
    }
}
