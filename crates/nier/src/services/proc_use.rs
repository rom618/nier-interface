use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    OpenFile,
    Cwd,
    Exe,
    Map,
    Arg,
    Env,
}

impl How {
    pub fn label(self) -> &'static str {
        match self {
            How::OpenFile => "open file",
            How::Cwd => "cwd",
            How::Exe => "program",
            How::Map => "mapped file",
            How::Arg => "arguments",
            How::Env => "CARGO_TARGET_DIR",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub comm: String,
    pub how: How,
}

impl Holder {
    pub fn reason(&self) -> String {
        format!("in use: {} pid {} ({})", self.comm, self.pid, self.how.label())
    }
}

const CARGO_COMMS: [&str; 4] = ["rustc", "rustdoc", "clippy-driver", "rust-analyzer"];
const DELETED: &str = " (deleted)";
const TARGET_DIR_KEYS: [&str; 3] = ["CARGO_TARGET_DIR=", "CARGO_BUILD_TARGET_DIR=", "build.target-dir="];

fn is_cargo_family(comm: &str) -> bool {
    comm == "cargo" || comm.starts_with("cargo-") || CARGO_COMMS.contains(&comm)
}

fn undeleted(path: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(path.strip_suffix(DELETED.as_bytes()).unwrap_or(path)))
}

fn link_of(path: &Path) -> std::io::Result<PathBuf> {
    Ok(undeleted(std::fs::read_link(path)?.as_os_str().as_bytes()))
}

fn mapped(maps: &[u8]) -> impl Iterator<Item = PathBuf> {
    maps.split(|b| *b == b'\n').filter_map(|line| Some(undeleted(&line[line.iter().position(|b| *b == b'/')?..])))
}

fn denied<T>(result: &std::io::Result<T>) -> bool {
    result.as_ref().is_err_and(|e| e.kind() == ErrorKind::PermissionDenied)
}

fn arg_names(arg: &str, path: &str) -> bool {
    arg.match_indices(path).any(|(i, _)| arg[i + path.len()..].chars().next().is_none_or(|c| c == '/'))
}

fn option<'a>(args: &'a [String], i: usize, name: &str) -> Option<&'a str> {
    if args[i] == name { args.get(i + 1).map(String::as_str) } else { args[i].strip_prefix(name)?.strip_prefix('=') }
}

fn resolve(value: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let p = Path::new(value);
    let joined = if p.is_absolute() { p.to_path_buf() } else { cwd?.join(p) };
    Some(std::fs::canonicalize(&joined).unwrap_or(joined))
}

fn nul_fields(path: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read(path) else { return Vec::new() };
    raw.split(|b| *b == 0).filter(|f| !f.is_empty()).map(|f| String::from_utf8_lossy(f).into_owned()).collect()
}

struct Scan<'a> {
    scope: &'a Path,
    paths: &'a [PathBuf],
    hits: HashMap<usize, How>,
}

impl Scan<'_> {
    fn hit(&mut self, i: usize, how: How) {
        let slot = self.hits.entry(i).or_insert(how);
        *slot = (*slot).min(how);
    }

    /// A build run for `at` writes into the `target` of its folder or of one above, often with no file open there.
    fn project(&mut self, at: &Path, how: How) {
        let builds_into = |p: &Path| p.file_name().is_some_and(|n| n == "target") && p.parent().is_some_and(|project| at.starts_with(project));
        let matched: Vec<usize> = self.paths.iter().enumerate().filter(|(_, p)| builds_into(p)).map(|(i, _)| i).collect();
        for i in matched {
            self.hit(i, how);
        }
    }

    fn link(&mut self, link: &Path, how: How) {
        if !link.starts_with(self.scope) {
            return;
        }
        let matched: Vec<usize> = self.paths.iter().enumerate().filter(|(_, p)| link.starts_with(p)).map(|(i, _)| i).collect();
        for i in matched {
            self.hit(i, how);
        }
    }
}

fn scan_process(dir: &Path, comm: &str, scope: &Path, paths: &[PathBuf]) -> (HashMap<usize, How>, bool) {
    let mut scan = Scan { scope, paths, hits: HashMap::new() };
    let fds = std::fs::read_dir(dir.join("fd"));
    let cwd = link_of(&dir.join("cwd"));
    let maps = std::fs::read(dir.join("maps"));
    let blind = denied(&fds) || denied(&cwd) || denied(&maps);
    if let Ok(fds) = fds {
        for fd in fds.flatten() {
            if let Some(link) = link_of(&fd.path()).ok().filter(|l| l.is_absolute()) {
                scan.link(&link, How::OpenFile);
            }
        }
    }
    let cwd = cwd.ok();
    if let Some(c) = &cwd {
        scan.link(c, How::Cwd);
    }
    if let Ok(e) = link_of(&dir.join("exe")) {
        scan.link(&e, How::Exe);
    }
    for file in mapped(&maps.unwrap_or_default()) {
        scan.link(&file, How::Map);
    }
    if is_cargo_family(comm) {
        if let Some(c) = cwd.as_deref().filter(|_| comm != "rust-analyzer") {
            scan.project(c, How::Cwd);
        }
        let args = nul_fields(&dir.join("cmdline"));
        for (i, arg) in args.iter().enumerate() {
            let keyed = TARGET_DIR_KEYS.iter().find_map(|key| arg.split_once(key)).map(|(_, v)| v.trim_matches(['"', '\'']));
            if let Some(t) = option(&args, i, "--target-dir").or(keyed).and_then(|v| resolve(v, cwd.as_deref())) {
                scan.link(&t, How::Arg);
            }
            if let Some(manifest) = option(&args, i, "--manifest-path").and_then(|v| resolve(v, cwd.as_deref())) {
                scan.project(&manifest, How::Arg);
            }
            for (idx, p) in paths.iter().enumerate() {
                if arg_names(arg, &p.to_string_lossy()) {
                    scan.hit(idx, How::Arg);
                }
            }
        }
        for var in nul_fields(&dir.join("environ")) {
            let value = var.strip_prefix("CARGO_TARGET_DIR=").or_else(|| var.strip_prefix("CARGO_BUILD_TARGET_DIR="));
            if let Some(t) = value.and_then(|v| resolve(v, cwd.as_deref())) {
                scan.link(&t, How::Env);
            }
        }
    }
    (scan.hits, blind)
}

#[derive(Debug, Default)]
pub struct Holders {
    pub held: HashMap<PathBuf, Holder>,
    /// Processes of this user whose files could not be read: they count as using nothing.
    pub unreadable: usize,
}

pub fn holders(proc_root: &Path, scope: &Path, paths: &[PathBuf]) -> std::io::Result<Holders> {
    let mut out = Holders::default();
    let me = std::fs::metadata("/proc/self")?.uid();
    let rd = std::fs::read_dir(proc_root)?;
    let mut pids: Vec<(u32, PathBuf)> = rd.flatten().filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path()))).collect();
    pids.sort();
    // Nier holds cargo's locks itself while it checks a folder.
    pids.retain(|(pid, _)| *pid != std::process::id());
    for (pid, dir) in pids {
        let mine = || std::fs::metadata(&dir).is_ok_and(|m| m.uid() == me);
        let comm = std::fs::read_to_string(dir.join("comm"));
        if denied(&comm) && mine() {
            out.unreadable += 1;
        }
        let Ok(comm) = comm else { continue };
        let comm = comm.trim().to_string();
        let (hits, blind) = scan_process(&dir, &comm, scope, paths);
        if blind && mine() {
            out.unreadable += 1;
        }
        for (i, how) in hits {
            out.held.entry(paths[i].clone()).or_insert_with(|| Holder { pid, comm: comm.clone(), how });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Fake {
        _dir: tempfile::TempDir,
        proc_root: PathBuf,
        scope: PathBuf,
        target: PathBuf,
    }

    fn fake() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let scope = root.join("scratch");
        let target = scope.join("t");
        std::fs::create_dir_all(target.join("debug/deps")).unwrap();
        std::fs::create_dir_all(scope.join("t-other")).unwrap();
        std::fs::create_dir_all(root.join("elsewhere")).unwrap();
        let proc_root = root.join("proc");
        std::fs::create_dir_all(&proc_root).unwrap();
        Fake { _dir: dir, proc_root, scope, target }
    }

    fn process(f: &Fake, pid: u32, comm: &str) -> PathBuf {
        let p = f.proc_root.join(pid.to_string());
        std::fs::create_dir_all(p.join("fd")).unwrap();
        std::fs::write(p.join("comm"), format!("{comm}\n")).unwrap();
        p
    }

    fn found(f: &Fake) -> HashMap<PathBuf, Holder> {
        holders(&f.proc_root, &f.scope, std::slice::from_ref(&f.target)).unwrap().held
    }

    fn nul(parts: &[String]) -> Vec<u8> {
        parts.iter().flat_map(|p| p.bytes().chain(std::iter::once(0))).collect()
    }

    fn only(f: &Fake) -> Holder {
        found(f).remove(&f.target).expect("a holder")
    }

    #[test]
    fn a_cwd_an_open_file_and_a_deleted_program_under_the_target_are_found() {
        let f = fake();
        let p = process(&f, 10, "sleep");
        symlink(f.target.join("debug"), p.join("cwd")).unwrap();
        assert_eq!(only(&f), Holder { pid: 10, comm: "sleep".into(), how: How::Cwd });
        symlink(f.target.join("debug/.cargo-lock"), p.join("fd/3")).unwrap();
        assert_eq!(only(&f).how, How::OpenFile);
        let q = process(&f, 5, "x-123");
        symlink(format!("{}/debug/deps/x-123 (deleted)", f.target.display()), q.join("exe")).unwrap();
        assert_eq!(only(&f), Holder { pid: 5, comm: "x-123".into(), how: How::Exe });
    }

    #[test]
    fn cargo_arguments_and_environment_are_read_for_the_cargo_family_only() {
        let f = fake();
        let t = f.target.display().to_string();
        let p = process(&f, 20, "cargo");
        std::fs::write(p.join("cmdline"), nul(&["cargo".into(), "build".into(), format!("--target-dir={t}")])).unwrap();
        assert_eq!(only(&f).how, How::Arg);
        std::fs::write(p.join("cmdline"), nul(&["cargo".into(), "build".into(), "--target-dir".into(), t.clone()])).unwrap();
        assert_eq!(only(&f).how, How::Arg);
        std::fs::remove_dir_all(&p).unwrap();
        let r = process(&f, 21, "rustc");
        std::fs::write(r.join("cmdline"), nul(&["rustc".into(), "-L".into(), format!("dependency={t}/debug/deps")])).unwrap();
        assert_eq!(only(&f).how, How::Arg);
        std::fs::remove_dir_all(&r).unwrap();
        let c = process(&f, 22, "cargo");
        std::fs::write(c.join("environ"), nul(&["HOME=/x".into(), format!("CARGO_TARGET_DIR={t}")])).unwrap();
        assert_eq!(only(&f).how, How::Env);
        std::fs::remove_dir_all(&c).unwrap();
        let rel = process(&f, 23, "cargo");
        std::fs::write(rel.join("environ"), nul(&["CARGO_TARGET_DIR=out".into()])).unwrap();
        symlink(&f.scope, rel.join("cwd")).unwrap();
        std::fs::create_dir_all(f.scope.join("out")).unwrap();
        let paths = [f.scope.join("out")];
        assert_eq!(holders(&f.proc_root, &f.scope, &paths).unwrap().held.get(&paths[0]).map(|h| h.how), Some(How::Env));
        std::fs::remove_dir_all(&rel).unwrap();
        let bash = process(&f, 24, "bash");
        std::fs::write(bash.join("environ"), nul(&[format!("CARGO_TARGET_DIR={t}")])).unwrap();
        std::fs::write(bash.join("cmdline"), nul(&["bash".into(), format!("--target-dir={t}")])).unwrap();
        assert!(found(&f).is_empty());
    }

    #[test]
    fn a_cargo_process_in_or_below_a_project_holds_its_target() {
        let f = fake();
        let project = f.scope.join("project");
        for folder in ["project/target", "project/target-old", "project/crates/x", "other"] {
            std::fs::create_dir_all(f.scope.join(folder)).unwrap();
        }
        for manifest in ["project/Cargo.toml", "project/crates/x/Cargo.toml"] {
            std::fs::write(f.scope.join(manifest), "").unwrap();
        }
        let paths = [project.join("target"), project.join("target-old")];
        let held = |comm: &str, cwd: &Path, args: &[&str]| {
            let p = process(&f, 70, comm);
            symlink(cwd, p.join("cwd")).unwrap();
            std::fs::write(p.join("cmdline"), nul(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())).unwrap();
            let got = holders(&f.proc_root, &f.scope, &paths).unwrap().held;
            std::fs::remove_dir_all(&p).unwrap();
            assert!(!got.contains_key(&paths[1]), "{comm} {cwd:?} {args:?}");
            got.get(&paths[0]).map(|h| h.how)
        };
        for comm in ["cargo", "cargo-nextest", "rustc", "rustdoc", "clippy-driver"] {
            assert_eq!(held(comm, &project, &[]), Some(How::Cwd), "{comm}");
        }
        assert_eq!(held("cargo", &project.join("crates/x"), &[]), Some(How::Cwd));
        for comm in ["bash", "rust-analyzer"] {
            assert_eq!(held(comm, &project, &[]), None, "{comm}");
        }
        for cwd in [f.scope.clone(), f.scope.join("other")] {
            assert_eq!(held("cargo", &cwd, &[]), None, "{cwd:?}");
        }
        let elsewhere = f.scope.join("other");
        let t = paths[0].display().to_string();
        let manifest = project.join("Cargo.toml").display().to_string();
        for args in [vec!["--manifest-path".to_string(), manifest.clone()], vec![format!("--manifest-path={manifest}")], vec!["--manifest-path=../project/crates/x/Cargo.toml".to_string()]] {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            assert_eq!(held("cargo", &elsewhere, &args), Some(How::Arg), "{args:?}");
        }
        for args in ["CARGO_TARGET_DIR=../project/target", "CARGO_BUILD_TARGET_DIR=../project/target", "build.target-dir=\"../project/target\""] {
            assert_eq!(held("cargo", &elsewhere, &["--config", args]), Some(How::Arg), "{args} {t}");
        }
    }

    #[test]
    fn a_target_dir_given_through_a_symlink_is_found() {
        let f = fake();
        let alias = f.scope.parent().unwrap().join("alias");
        symlink(&f.target, &alias).unwrap();
        let p = process(&f, 25, "cargo");
        std::fs::write(p.join("environ"), nul(&[format!("CARGO_TARGET_DIR={}", alias.display())])).unwrap();
        assert_eq!(only(&f).how, How::Env);
    }

    #[test]
    fn a_proc_folder_that_cannot_be_listed_is_an_error() {
        let f = fake();
        assert!(holders(&f.proc_root.join("missing"), &f.scope, std::slice::from_ref(&f.target)).is_err());
    }

    #[test]
    fn a_sibling_with_the_same_name_prefix_does_not_match() {
        let f = fake();
        let p = process(&f, 30, "sleep");
        symlink(f.scope.join("t-other"), p.join("cwd")).unwrap();
        let c = process(&f, 31, "cargo");
        std::fs::write(c.join("cmdline"), nul(&["cargo".into(), format!("--target-dir={}-other", f.target.display())])).unwrap();
        assert!(found(&f).is_empty());
    }

    #[test]
    fn links_outside_the_scope_are_ignored() {
        let f = fake();
        let p = process(&f, 40, "sleep");
        symlink(f.scope.parent().unwrap().join("elsewhere"), p.join("cwd")).unwrap();
        symlink("socket:[123]", p.join("fd/4")).unwrap();
        assert!(found(&f).is_empty());
    }

    #[test]
    fn a_process_that_cannot_be_read_is_skipped_and_the_others_are_still_found() {
        use std::os::unix::fs::PermissionsExt;
        let f = fake();
        std::fs::create_dir_all(f.proc_root.join("50")).unwrap();
        let locked = process(&f, 51, "locked");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o0)).unwrap();
        let ok = process(&f, 52, "sleep");
        symlink(&f.target, ok.join("cwd")).unwrap();
        let half = process(&f, 53, "half");
        std::fs::set_permissions(half.join("fd"), std::fs::Permissions::from_mode(0o0)).unwrap();
        let got = holders(&f.proc_root, &f.scope, std::slice::from_ref(&f.target)).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(half.join("fd"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!((got.held.get(&f.target).map(|h| h.pid), got.unreadable), (Some(52), 2));
    }

    #[test]
    fn a_file_mapped_from_the_target_is_found_even_once_deleted() {
        let f = fake();
        let t = f.target.display();
        let p = process(&f, 60, "python3");
        std::fs::write(p.join("maps"), format!("7f00-7f01 r-xp 00000000 fd:00 12 /usr/lib/libc.so.6\n7f02-7f03 rw-p 00000000 00:00 0 [heap]\n7f04-7f05 r-xp 00000000 fd:00 13                    {t}/debug/deps/lib x.so (deleted)\n")).unwrap();
        assert_eq!(only(&f), Holder { pid: 60, comm: "python3".into(), how: How::Map });
        std::fs::write(p.join("maps"), format!("7f00-7f01 r-xp 00000000 fd:00 12 {t}-other/lib.so\n")).unwrap();
        assert!(found(&f).is_empty());
    }
}
