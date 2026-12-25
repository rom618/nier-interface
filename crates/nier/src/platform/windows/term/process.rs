use super::super::handle;
use super::super::security::Sid;
use std::collections::BTreeMap;
use std::ffi::{OsString, c_void};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::OwnedHandle;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, InitializeProcThreadAttributeList, OpenProcess, OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
};

/// Longest command line CreateProcessW takes, its NUL included.
const MAX_COMMAND_LINE: usize = 32_767;

pub fn open(pid: u32) -> io::Result<OwnedHandle> {
    // SAFETY: no pointer is passed; a failure returns null.
    handle::owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
}

pub fn same_user(process: &OwnedHandle) -> io::Result<bool> {
    Ok(Sid::of_process(handle::raw(process))? == Sid::current()?)
}

/// The program file name without its `.exe`.
pub fn program_name(process: &OwnedHandle) -> io::Result<String> {
    let mut buffer = vec![0u16; MAX_COMMAND_LINE];
    let mut len = buffer.len() as u32;
    // SAFETY: `len` is the length of the buffer; on success it becomes the length of the name.
    handle::check(unsafe { QueryFullProcessImageNameW(handle::raw(process), 0, buffer.as_mut_ptr(), &mut len) })?;
    let path = OsString::from_wide(&buffer[..len as usize]);
    let path = Path::new(&path);
    let name = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) { path.file_stem() } else { path.file_name() };
    Ok(name.unwrap_or_default().to_string_lossy().into_owned())
}

/// The environment Windows gives this user at sign-in, read again from the registry; nothing of this process is in it.
pub fn user_environment() -> io::Result<Vec<(OsString, OsString)>> {
    let mut token = null_mut();
    // SAFETY: `token` is a valid place for the new handle.
    handle::check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut token) })?;
    let token = handle::owned(token)?;
    let mut block: *mut c_void = null_mut();
    // SAFETY: `block` receives the new block; 0 keeps the environment of this process out of it.
    handle::check(unsafe { CreateEnvironmentBlock(&mut block, handle::raw(&token), 0) })?;
    let mut out = Vec::new();
    let mut at = block.cast::<u16>().cast_const();
    loop {
        // SAFETY: the block is a list of NUL terminated entries ended by an empty one.
        let len = (0..).take_while(|i| unsafe { *at.add(*i) } != 0).count();
        if len == 0 {
            break;
        }
        // SAFETY: `len` units before the NUL are initialised.
        let entry = unsafe { std::slice::from_raw_parts(at, len) };
        // Names such as `=C:` start with the separator.
        if let Some(split) = entry.iter().skip(1).position(|c| *c == u16::from(b'=')).map(|i| i + 1) {
            out.push((OsString::from_wide(&entry[..split]), OsString::from_wide(&entry[split + 1..])));
        }
        // SAFETY: the next entry starts after the NUL of this one.
        at = unsafe { at.add(len + 1) };
    }
    // SAFETY: the block came from CreateEnvironmentBlock and is freed once.
    unsafe { DestroyEnvironmentBlock(block) };
    Ok(out)
}

/// The block CreateProcessW reads: `extra` over `base`, names compared without case, sorted.
pub fn environment_block(base: Vec<(OsString, OsString)>, extra: &[(String, String)]) -> io::Result<Vec<u16>> {
    let mut all = BTreeMap::new();
    let extra = extra.iter().map(|(k, v)| (OsString::from(k), OsString::from(v)));
    for (name, value) in base {
        all.insert(name.to_string_lossy().to_uppercase(), (name, value));
    }
    for (name, value) in extra {
        let text = name.to_string_lossy();
        if text.is_empty() || text.contains(['=', '\0']) || value.to_string_lossy().contains('\0') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("not an environment variable name or value: {text:?}")));
        }
        all.insert(text.to_uppercase(), (name, value));
    }
    let mut block = Vec::new();
    for (name, value) in all.into_values() {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

/// One argument as `CommandLineToArgvW` and the C runtime read it back.
fn quote(arg: &str, line: &mut String) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        line.push_str(arg);
        return;
    }
    line.push('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        if c == '"' {
            line.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        line.push(c);
    }
    line.extend(std::iter::repeat_n('\\', backslashes));
    line.push('"');
}

pub fn command_line(argv: &[String]) -> io::Result<Vec<u16>> {
    let invalid = |text: String| io::Error::new(io::ErrorKind::InvalidInput, text);
    let Some((program, args)) = argv.split_first() else { return Err(invalid("no program to run".into())) };
    // The program name has its own rule: quotes only, no escapes.
    if program.is_empty() || program.contains('"') || argv.iter().any(|a| a.contains('\0')) {
        return Err(invalid(format!("cannot run {program:?}")));
    }
    let mut line = if program.contains([' ', '\t']) { format!("\"{program}\"") } else { program.clone() };
    for arg in args {
        line.push(' ');
        quote(arg, &mut line);
    }
    let mut wide: Vec<u16> = line.encode_utf16().collect();
    wide.push(0);
    if wide.len() > MAX_COMMAND_LINE {
        return Err(invalid(format!("the command line is {} characters long, over the {MAX_COMMAND_LINE} Windows limit", wide.len())));
    }
    Ok(wide)
}

/// What a new process receives besides its command line. The values set must outlive the list.
pub struct Attributes(Vec<usize>);

impl Attributes {
    pub fn new(count: u32) -> io::Result<Self> {
        let mut size = 0;
        // SAFETY: a null list only asks for the size.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: the buffer holds `size` bytes.
        handle::check(unsafe { InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), count, 0, &mut size) })?;
        Ok(Self(list))
    }

    /// # Safety
    /// `value` and `size` must be what `attribute` documents, and `value` must live until the process is created.
    pub unsafe fn set(&mut self, attribute: u32, value: *const c_void, size: usize) -> io::Result<()> {
        // SAFETY: the list is initialised; the caller answers for the value.
        handle::check(unsafe { UpdateProcThreadAttribute(self.0.as_mut_ptr().cast(), 0, attribute as usize, value, size, null_mut(), null()) })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialised by `new`.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

pub struct Start<'a> {
    pub command_line: Vec<u16>,
    pub environment: &'a [u16],
    pub cwd: Option<&'a Path>,
    pub flags: u32,
    pub attributes: Option<&'a mut Attributes>,
}

/// Starts a process that inherits no handle of this one, not even its standard streams.
pub fn create(mut start: Start<'_>) -> io::Result<(OwnedHandle, u32)> {
    let cwd = start.cwd.map(|dir| handle::wide(dir.as_os_str())).transpose()?;
    // SAFETY: zero is a valid value of these plain structures.
    let (mut info, mut made): (STARTUPINFOEXW, PROCESS_INFORMATION) = unsafe { (zeroed(), zeroed()) };
    // Null standard handles, or Windows would copy those of this process into a console program.
    info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    info.StartupInfo.cb = size_of::<STARTUPINFOW>() as u32;
    let mut flags = start.flags | CREATE_UNICODE_ENVIRONMENT;
    if let Some(list) = start.attributes.as_mut() {
        info.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        info.lpAttributeList = list.0.as_mut_ptr().cast();
        flags |= EXTENDED_STARTUPINFO_PRESENT;
    }
    let cwd = cwd.as_ref().map_or(null(), |c| c.as_ptr());
    // SAFETY: the strings and the block are NUL terminated, `info` carries its size, and the attribute list is alive.
    handle::check(unsafe { CreateProcessW(null(), start.command_line.as_mut_ptr(), null(), null(), 0, flags, start.environment.as_ptr().cast(), cwd, (&raw const info).cast::<STARTUPINFOW>(), &mut made) })?;
    drop(handle::owned(made.hThread)?);
    Ok((handle::owned(made.hProcess)?, made.dwProcessId))
}
