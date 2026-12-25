use super::super::handle;
use crate::platform::term_wire::Console;
use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::io::OwnedHandle;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{FARPROC, HANDLE};
use windows_sys::Win32::System::Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::core::HRESULT;

pub const LIBRARY: &str = "conpty.dll";
pub const SERVER: &str = "OpenConsole.exe";

type CreateFn = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> HRESULT;
type CloseFn = unsafe extern "system" fn(HPCON);

/// The pseudo console functions in use: those of the pair shipped next to the program, or those of Windows.
#[derive(Clone, Copy)]
pub struct Api {
    create: CreateFn,
    close: CloseFn,
    pub kind: Console,
}

fn symbol(library: *mut c_void, name: &'static [u8]) -> io::Result<unsafe extern "system" fn() -> isize> {
    // SAFETY: the library is loaded and the name is NUL terminated.
    let found: FARPROC = unsafe { GetProcAddress(library, name.as_ptr()) };
    found.ok_or_else(io::Error::last_os_error)
}

fn bundled(library: &Path) -> io::Result<Api> {
    let path = handle::wide_path(library)?;
    // SAFETY: the name is a NUL terminated full path.
    let module = unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    let create = symbol(module, b"ConptyCreatePseudoConsole\0")?;
    let close = symbol(module, b"ConptyClosePseudoConsole\0")?;
    // SAFETY: these are the types conpty.h declares for the two names; the library is never unloaded.
    unsafe {
        Ok(Api {
            create: std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateFn>(create),
            close: std::mem::transmute::<unsafe extern "system" fn() -> isize, CloseFn>(close),
            kind: Console::Bundled,
        })
    }
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: both outputs are valid places; the handles are not inheritable.
    handle::check(unsafe { CreatePipe(&mut read, &mut write, null(), 0) })?;
    Ok((handle::owned(read)?, handle::owned(write)?))
}

impl Api {
    /// The library finds its console server next to itself, and takes the one of Windows without saying so when it is missing.
    pub fn load(dir: &Path) -> io::Result<Self> {
        if dir.join(LIBRARY).is_file() && dir.join(SERVER).is_file() {
            return bundled(&dir.join(LIBRARY));
        }
        Ok(Self { create: CreatePseudoConsole, close: ClosePseudoConsole, kind: Console::System })
    }

    /// A console with the stream that types into it and the stream it draws on.
    pub fn open(&self, cols: i16, rows: i16) -> io::Result<(PseudoConsole, File, File)> {
        let (keys_read, keys_write) = pipe()?;
        let (screen_read, screen_write) = pipe()?;
        let mut console: HPCON = 0;
        // SAFETY: the two ends are open pipes and `console` is a valid place.
        let result = unsafe { (self.create)(COORD { X: cols, Y: rows }, handle::raw(&keys_read), handle::raw(&screen_write), 0, &mut console) };
        if result < 0 {
            return Err(io::Error::other(format!("cannot create the pseudo console: 0x{:08x}", result as u32)));
        }
        // The console holds its own copies of the two other ends.
        Ok((PseudoConsole { handle: console, close: self.close }, File::from(keys_write), File::from(screen_read)))
    }
}

pub struct PseudoConsole {
    handle: HPCON,
    close: CloseFn,
}

impl PseudoConsole {
    /// The value of `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE`: the handle itself, not its address.
    pub fn attribute(&self) -> *const c_void {
        self.handle as *const c_void
    }
}

impl Drop for PseudoConsole {
    /// Can block until what the console still draws is read.
    fn drop(&mut self) {
        // SAFETY: the handle came from the matching create function and is closed once.
        unsafe { (self.close)(self.handle) };
    }
}
