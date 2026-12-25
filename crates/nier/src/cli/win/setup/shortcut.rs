//! The Start menu shortcut, through the shell's own object so that any user name works.

use std::ffi::c_void;
use std::io;
use std::mem::transmute_copy;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows_sys::core::{GUID, HRESULT};

const SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const SHELL_LINK_W: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const PERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

// Places in the method tables of IUnknown, IShellLinkW and IPersistFile.
const QUERY_INTERFACE: usize = 0;
const RELEASE: usize = 2;
const GET_PATH: usize = 3;
const SET_DESCRIPTION: usize = 7;
const SET_WORKING_DIRECTORY: usize = 9;
const SET_PATH: usize = 20;
const LOAD: usize = 5;
const SAVE: usize = 6;
const RAW_PATH: u32 = 4;

type SetText = unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT;

fn check(result: HRESULT) -> io::Result<()> {
    if result >= 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(result)) }
}

/// The method number `index` of a COM object.
///
/// # Safety
/// `object` is a live COM object and `F` is the signature of that method.
unsafe fn method<F>(object: *mut c_void, index: usize) -> F {
    // SAFETY: a COM object starts with a pointer to its table of function pointers.
    unsafe {
        let table = *object.cast::<*const *const c_void>();
        transmute_copy(&*table.add(index))
    }
}

struct Com(*mut c_void);

impl Com {
    fn query(&self, interface: &GUID) -> io::Result<Com> {
        let mut out = null_mut();
        // SAFETY: the first method of every COM object, with its documented signature.
        let query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = unsafe { method(self.0, QUERY_INTERFACE) };
        // SAFETY: the object is live and `out` is a valid place.
        check(unsafe { query(self.0, interface, &mut out) })?;
        Ok(Com(out))
    }

    fn set_text(&self, index: usize, text: &Path) -> io::Result<()> {
        let wide: Vec<u16> = text.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `index` names a method taking one string.
        let set: SetText = unsafe { method(self.0, index) };
        // SAFETY: the text is NUL terminated and outlives the call.
        check(unsafe { set(self.0, wide.as_ptr()) })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: the third method of every COM object.
        let release: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { method(self.0, RELEASE) };
        // SAFETY: this value holds one reference.
        unsafe { release(self.0) };
    }
}

/// Runs `work` on a new shell link, with COM started on this thread.
fn with_link<T>(work: impl FnOnce(&Com) -> io::Result<T>) -> io::Result<T> {
    // SAFETY: no pointer is passed. A thread already started another way keeps its way.
    let started = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    let mut object = null_mut();
    // SAFETY: the identifiers are constants and `object` is a valid place.
    let created = check(unsafe { CoCreateInstance(&SHELL_LINK, null_mut(), CLSCTX_INPROC_SERVER, &SHELL_LINK_W, &mut object) });
    let done = created.and_then(|()| work(&Com(object)));
    if started >= 0 {
        // SAFETY: pairs the successful start above; every object is released.
        unsafe { CoUninitialize() };
    }
    done
}

pub fn write(shortcut: &Path, target: &Path, description: &str) -> io::Result<()> {
    if let Some(dir) = shortcut.parent() {
        std::fs::create_dir_all(dir)?;
    }
    with_link(|link| {
        link.set_text(SET_PATH, target)?;
        link.set_text(SET_DESCRIPTION, Path::new(description))?;
        if let Some(dir) = target.parent() {
            link.set_text(SET_WORKING_DIRECTORY, dir)?;
        }
        let file = link.query(&PERSIST_FILE)?;
        let wide: Vec<u16> = shortcut.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: IPersistFile::Save with its documented signature.
        let save: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT = unsafe { method(file.0, SAVE) };
        // SAFETY: the name is NUL terminated and outlives the call.
        check(unsafe { save(file.0, wide.as_ptr(), 1) })
    })
}

/// What the shortcut starts.
pub fn target(shortcut: &Path) -> io::Result<PathBuf> {
    with_link(|link| {
        let file = link.query(&PERSIST_FILE)?;
        let wide: Vec<u16> = shortcut.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: IPersistFile::Load with its documented signature.
        let load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT = unsafe { method(file.0, LOAD) };
        // SAFETY: the name is NUL terminated; 0 opens for reading.
        check(unsafe { load(file.0, wide.as_ptr(), 0) })?;
        let mut path = [0u16; 1024];
        // SAFETY: IShellLinkW::GetPath with its documented signature.
        let get: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> HRESULT = unsafe { method(link.0, GET_PATH) };
        // SAFETY: the buffer has the length given; the file information is not asked for.
        check(unsafe { get(link.0, path.as_mut_ptr(), path.len() as i32, null_mut(), RAW_PATH) })?;
        let length = path.iter().position(|c| *c == 0).unwrap_or(path.len());
        Ok(PathBuf::from(std::ffi::OsString::from_wide(&path[..length])))
    })
}
