use super::handle;
use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW, SetSecurityInfo};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetAclInformation, GetSecurityDescriptorDacl, GetTokenInformation, IsWellKnownSid,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const ACE_ALLOWED: u8 = 0;
const ACE_DENIED: u8 = 1;

/// Memory Windows allocated with `LocalAlloc`.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from a call documented to be freed with LocalFree, and is freed once.
            unsafe { LocalFree(self.0) };
        }
    }
}

/// The user a process runs as.
pub struct Sid(Vec<u64>);

impl Sid {
    pub fn current() -> io::Result<Self> {
        // SAFETY: the pseudo handle of this process needs no closing.
        Self::of_process(unsafe { GetCurrentProcess() })
    }

    pub fn of_process(process: HANDLE) -> io::Result<Self> {
        let mut token = null_mut();
        // SAFETY: `token` is a valid place for the new handle.
        handle::check(unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) })?;
        let token = handle::owned(token)?;
        let mut needed = 0u32;
        // SAFETY: a null buffer of length 0 only asks for the size.
        unsafe { GetTokenInformation(handle::raw(&token), TokenUser, null_mut(), 0, &mut needed) };
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
        // SAFETY: the buffer holds at least `needed` bytes and is aligned for TOKEN_USER.
        handle::check(unsafe { GetTokenInformation(handle::raw(&token), TokenUser, buffer.as_mut_ptr().cast(), needed, &mut needed) })?;
        Ok(Self(buffer))
    }

    fn as_ptr(&self) -> PSID {
        // SAFETY: the buffer was filled as a TOKEN_USER, whose SID points into the same buffer.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    pub fn text(&self) -> io::Result<String> {
        let mut out = null_mut();
        // SAFETY: the SID is valid; `out` receives a LocalAlloc'd string.
        handle::check(unsafe { ConvertSidToStringSidW(self.as_ptr(), &mut out) })?;
        let _owned = Local(out.cast());
        // SAFETY: the string is NUL terminated.
        let len = (0..).take_while(|i| unsafe { *out.add(*i) } != 0).count();
        // SAFETY: `len` units before the NUL are initialised.
        Ok(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(out, len) }))
    }
}

impl PartialEq for Sid {
    fn eq(&self, other: &Self) -> bool {
        // SAFETY: both SIDs live in their owners' buffers.
        unsafe { EqualSid(self.as_ptr(), other.as_ptr()) != 0 }
    }
}

pub struct Descriptor(Local);

impl Descriptor {
    pub fn from_sddl(sddl: &str) -> io::Result<Self> {
        let wide = handle::wide(OsStr::new(sddl))?;
        let mut out: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `wide` is NUL terminated; `out` receives a LocalAlloc'd descriptor.
        handle::check(unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide.as_ptr(), SDDL_REVISION_1, &mut out, null_mut()) })?;
        Ok(Self(Local(out)))
    }

    /// Full control for this user, SYSTEM and Administrators, nothing inherited.
    pub fn private(dir: bool) -> io::Result<Self> {
        let user = Sid::current()?.text()?;
        let inherit = if dir { "OICI" } else { "" };
        Self::from_sddl(&format!("D:P(A;{inherit};FA;;;{user})(A;{inherit};FA;;;SY)(A;{inherit};FA;;;BA)"))
    }

    /// Full control of a pipe for this user and SYSTEM.
    pub fn pipe() -> io::Result<Self> {
        let user = Sid::current()?.text()?;
        Self::from_sddl(&format!("D:P(A;;FA;;;{user})(A;;FA;;;SY)"))
    }

    /// Borrows the descriptor: keep `self` alive while the result is in use.
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.0.0, bInheritHandle: 0 }
    }

    fn dacl(&self) -> io::Result<*mut ACL> {
        let (mut present, mut defaulted, mut dacl) = (0, 0, null_mut());
        // SAFETY: the descriptor is valid and the three outputs are valid places.
        handle::check(unsafe { GetSecurityDescriptorDacl(self.0.0, &mut present, &mut dacl, &mut defaulted) })?;
        if present == 0 || dacl.is_null() {
            return Err(io::Error::other("the security descriptor has no access list"));
        }
        Ok(dacl)
    }

    pub fn apply_to_path(&self, path: &Path) -> io::Result<()> {
        let wide = handle::wide_path(path)?;
        let dacl = self.dacl()?;
        let what = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
        // SAFETY: the name is NUL terminated and the list lives as long as `self`.
        handle::status(unsafe { SetNamedSecurityInfoW(wide.as_ptr(), SE_FILE_OBJECT, what, null_mut(), null_mut(), dacl, null()) })
    }

    /// The file must be open with `WRITE_DAC`.
    pub fn apply_to_file(&self, file: &File) -> io::Result<()> {
        let dacl = self.dacl()?;
        let what = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
        // SAFETY: the handle is open and the list lives as long as `self`.
        handle::status(unsafe { SetSecurityInfo(file.as_raw_handle(), SE_FILE_OBJECT, what, null_mut(), null_mut(), dacl, null()) })
    }
}

/// Whether nobody but this user, SYSTEM and Administrators is granted anything on `path`.
pub fn only_private(path: &Path) -> io::Result<bool> {
    let wide = handle::wide_path(path)?;
    let (mut dacl, mut descriptor): (*mut ACL, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
    // SAFETY: the name is NUL terminated; the descriptor is LocalAlloc'd and `dacl` points into it.
    handle::status(unsafe { GetNamedSecurityInfoW(wide.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut dacl, null_mut(), &mut descriptor) })?;
    let _owned = Local(descriptor);
    // No list at all grants everything to everyone.
    if dacl.is_null() {
        return Ok(false);
    }
    let user = Sid::current()?;
    // SAFETY: zero is a valid value of this plain structure.
    let mut size: ACL_SIZE_INFORMATION = unsafe { zeroed() };
    // SAFETY: `dacl` is valid and `size` has the length given.
    handle::check(unsafe { GetAclInformation(dacl, (&raw mut size).cast(), size_of::<ACL_SIZE_INFORMATION>() as u32, AclSizeInformation) })?;
    for index in 0..size.AceCount {
        let mut ace: *mut c_void = null_mut();
        // SAFETY: `index` is below the count of the list.
        handle::check(unsafe { GetAce(dacl, index, &mut ace) })?;
        // SAFETY: every entry starts with this header.
        match unsafe { (*ace.cast::<ACE_HEADER>()).AceType } {
            ACE_DENIED => {}
            ACE_ALLOWED => {
                // SAFETY: an allow entry holds its SID from `SidStart` on.
                let sid: PSID = unsafe { (&raw mut (*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast() };
                // SAFETY: `sid` and the user's SID are valid.
                let known = unsafe { EqualSid(sid, user.as_ptr()) != 0 || IsWellKnownSid(sid, WinLocalSystemSid) != 0 || IsWellKnownSid(sid, WinBuiltinAdministratorsSid) != 0 };
                if !known {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant_everyone(path: &Path) {
        let user = Sid::current().unwrap().text().unwrap();
        Descriptor::from_sddl(&format!("D:P(A;;FA;;;{user})(A;;FR;;;WD)")).unwrap().apply_to_path(path).unwrap();
    }

    #[test]
    fn a_private_list_is_read_back_and_one_more_reader_breaks_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        std::fs::write(&path, "k").unwrap();
        Descriptor::private(false).unwrap().apply_to_path(&path).unwrap();
        assert!(only_private(&path).unwrap());
        grant_everyone(&path);
        assert!(!only_private(&path).unwrap());
        assert!(only_private(&dir.path().join("none")).is_err());
    }

    #[test]
    fn the_user_sid_has_the_text_form() {
        assert!(Sid::current().unwrap().text().unwrap().starts_with("S-1-"));
        assert!(Sid::current().unwrap() == Sid::current().unwrap());
    }
}
