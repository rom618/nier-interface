use std::io;
use std::path::{Path, PathBuf};
use windows_sys::Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW};

pub const LIST_SEP: char = ';';

pub fn home_opt() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

pub fn runtime_dir() -> Option<PathBuf> {
    home_opt().map(|home| [".local", "state", "nier", "run"].iter().fold(home, |dir, part| dir.join(part)))
}

pub fn canonical(p: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(p)
}

/// A relative path as the API and the database spell it, with `/`.
pub fn slashed(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

pub fn hostname() -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut len = buffer.len() as u32;
    // SAFETY: `len` is the length of the buffer; on success it becomes the length of the name.
    let ok = unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, buffer.as_mut_ptr(), &mut len) };
    let name = String::from_utf16_lossy(buffer.get(..len as usize)?);
    (ok != 0 && !name.is_empty()).then_some(name)
}

pub fn machine_name() -> Option<String> {
    hostname()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_and_runtime_folders_are_under_the_profile() {
        let home = home_opt().unwrap();
        assert!(home.is_absolute());
        assert_eq!(runtime_dir().unwrap(), home.join(".local").join("state").join("nier").join("run"));
    }

    #[test]
    fn a_relative_path_is_spelled_with_slashes() {
        assert_eq!(slashed(&Path::new("out").join("a").join("b.txt")), "out/a/b.txt");
    }

    #[test]
    fn the_machine_has_a_name_and_canonical_paths_keep_the_plain_form() {
        assert!(hostname().is_some_and(|n| !n.is_empty()));
        let dir = tempfile::tempdir().unwrap();
        assert!(!canonical(dir.path()).unwrap().to_string_lossy().starts_with(r"\\?\"));
    }
}
