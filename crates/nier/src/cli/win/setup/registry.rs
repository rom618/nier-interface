//! The registry values setup owns. Their names are here only.

use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
pub use windows_sys::Win32::System::Registry::{REG_EXPAND_SZ, REG_SZ};
use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};

pub const NAME: &str = "Nier";
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Nier";
pub const ENVIRONMENT_KEY: &str = "Environment";
pub const PATH_VALUE: &str = "Path";
/// The folder setup added to the user's `Path`, kept in the uninstall entry.
pub const ADDED_PATH_VALUE: &str = "NierPathEntry";
/// Tests only: a key of the current user that stands for the whole of it.
const TEST_ROOT: &str = "NIER_SETUP_REGISTRY";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn status(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by this program and is closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

/// `None` when the key does not exist.
fn open(hive: HKEY, key: &str, access: u32) -> io::Result<Option<Key>> {
    let mut opened: HKEY = null_mut();
    // SAFETY: the name is NUL terminated and `opened` is a valid place.
    let code = unsafe { RegOpenKeyExW(hive, wide(key).as_ptr(), 0, access, &mut opened) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    status(code).map(|()| Some(Key(opened)))
}

fn create(hive: HKEY, key: &str) -> io::Result<Key> {
    let mut opened: HKEY = null_mut();
    // SAFETY: the name is NUL terminated; the optional pointers are null and `opened` is a valid place.
    status(unsafe { RegCreateKeyExW(hive, wide(key).as_ptr(), 0, null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, null(), &mut opened, null_mut()) })?;
    Ok(Key(opened))
}

/// The kind and the text of a value, `None` when it is not there.
fn query(hive: HKEY, key: &str, value: &str) -> io::Result<Option<(u32, String)>> {
    let Some(opened) = open(hive, key, KEY_QUERY_VALUE)? else { return Ok(None) };
    let name = wide(value);
    let (mut kind, mut size) = (0u32, 0u32);
    // SAFETY: a null data pointer asks for the size only.
    let code = unsafe { RegQueryValueExW(opened.0, name.as_ptr(), null(), &mut kind, null_mut(), &mut size) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    status(code)?;
    let mut data = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: `data` holds at least `size` bytes.
    status(unsafe { RegQueryValueExW(opened.0, name.as_ptr(), null(), &mut kind, data.as_mut_ptr().cast(), &mut size) })?;
    data.truncate(size as usize / 2);
    while data.last() == Some(&0) {
        data.pop();
    }
    Ok(Some((kind, String::from_utf16_lossy(&data))))
}

fn set(hive: HKEY, key: &str, value: &str, kind: u32, data: &[u8]) -> io::Result<()> {
    let opened = create(hive, key)?;
    let size = u32::try_from(data.len()).map_err(io::Error::other)?;
    // SAFETY: `data` is `size` bytes long and the name is NUL terminated.
    status(unsafe { RegSetValueExW(opened.0, wide(value).as_ptr(), 0, kind, data.as_ptr(), size) })
}

/// A value of the whole machine, read only.
pub fn machine(key: &str, value: &str) -> io::Result<Option<String>> {
    Ok(query(HKEY_LOCAL_MACHINE, key, value)?.map(|(_, text)| text))
}

/// The keys of the current user that setup reads and writes.
pub struct Registry(Option<String>);

impl Registry {
    pub fn from_env() -> Self {
        Self(std::env::var(TEST_ROOT).ok().filter(|v| !v.is_empty()))
    }

    /// What `NIER_SETUP_REGISTRY` set to `root` gives.
    pub fn rooted(root: &str) -> Self {
        Self(Some(root.to_string()))
    }

    fn at(&self, key: &str) -> String {
        match &self.0 {
            Some(root) => format!(r"{root}\{key}"),
            None => key.to_string(),
        }
    }

    pub fn get(&self, key: &str, value: &str) -> io::Result<Option<(u32, String)>> {
        query(HKEY_CURRENT_USER, &self.at(key), value)
    }

    pub fn text(&self, key: &str, value: &str) -> io::Result<Option<String>> {
        Ok(self.get(key, value)?.map(|(_, text)| text))
    }

    pub fn set_text(&self, key: &str, value: &str, kind: u32, text: &str) -> io::Result<()> {
        let data: Vec<u8> = wide(text).into_iter().flat_map(u16::to_le_bytes).collect();
        set(HKEY_CURRENT_USER, &self.at(key), value, kind, &data)
    }

    pub fn set_number(&self, key: &str, value: &str, number: u32) -> io::Result<()> {
        set(HKEY_CURRENT_USER, &self.at(key), value, REG_DWORD, &number.to_le_bytes())
    }

    pub fn delete_value(&self, key: &str, value: &str) -> io::Result<()> {
        let Some(opened) = open(HKEY_CURRENT_USER, &self.at(key), KEY_SET_VALUE)? else { return Ok(()) };
        // SAFETY: the key is open to write and the name is NUL terminated.
        match unsafe { RegDeleteValueW(opened.0, wide(value).as_ptr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            code => status(code),
        }
    }

    pub fn delete_key(&self, key: &str) -> io::Result<()> {
        // SAFETY: the name is NUL terminated.
        match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(&self.at(key)).as_ptr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            code => status(code),
        }
    }
}

/// Tells the running programs, Explorer first, that the user's variables changed.
pub fn broadcast_environment() {
    let name = wide(ENVIRONMENT_KEY);
    let mut answer = 0;
    // SAFETY: the text outlives the call, which waits for each window at most 5 s.
    unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, name.as_ptr() as isize, SMTO_ABORTIFHUNG, 5000, &mut answer) };
}
