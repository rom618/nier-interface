use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};

/// Above this many UTF-16 units a plain path may exceed what a direct Win32 call accepts.
const LONG_PATH: usize = 247;

/// Takes ownership of a handle a Win32 call just returned; its failure values become the last error.
pub fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle is valid and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

pub fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle()
}

pub fn check(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// For the calls that return their error code.
pub fn status(code: u32) -> io::Result<()> {
    if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) }
}

pub fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut out: Vec<u16> = text.encode_wide().collect();
    if out.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "text holds a NUL character"));
    }
    out.push(0);
    Ok(out)
}

/// A path for a direct Win32 call: a long one gets the `\\?\` form, as the standard library does.
pub fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    if path.as_os_str().encode_wide().count() < LONG_PATH {
        return wide(path.as_os_str());
    }
    let full = std::path::absolute(path)?;
    let text = full.as_os_str().to_string_lossy();
    if text.starts_with(r"\\?\") {
        return wide(full.as_os_str());
    }
    let (prefix, rest) = match full.as_os_str().to_str().and_then(|t| t.strip_prefix(r"\\")) {
        Some(share) => (r"\\?\UNC\", PathBuf::from(share)),
        None => (r"\\?\", full.clone()),
    };
    let mut long = std::ffi::OsString::from(prefix);
    long.push(rest.as_os_str());
    wide(&long)
}
