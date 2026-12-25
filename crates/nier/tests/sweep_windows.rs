#![cfg(windows)]
mod common;
use nier::services::proc_use::{self, Holder, How};
use nier::services::scratch_sweep;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Foundation::{CloseHandle, FreeLibrary};
use windows_sys::Win32::System::LibraryLoader::LoadLibraryExW;
use windows_sys::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY, UnmapViewOfFile};

const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";

/// A running cargo keeps every folder of the machine: the test that starts one runs alone.
static CARGO: RwLock<()> = RwLock::new(());

fn turn() -> RwLockReadGuard<'static, ()> {
    CARGO.read().unwrap_or_else(PoisonError::into_inner)
}

fn turn_alone() -> RwLockWriteGuard<'static, ()> {
    CARGO.write().unwrap_or_else(PoisonError::into_inner)
}

fn held(dir: &Path) -> Option<Holder> {
    proc_use::holders(Path::new(""), Path::new(""), &[dir.to_path_buf()]).unwrap().held.remove(dir)
}

/// This test program, as a holder is named.
fn me() -> String {
    std::env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().into_owned()
}

fn by_me(how: How) -> Option<Holder> {
    Some(Holder { pid: std::process::id(), comm: me(), how })
}

fn by_ping(running: &Running) -> Option<Holder> {
    Some(Holder { pid: running.pid(), comm: "PING".into(), how: How::OpenFile })
}

struct Running(Child);

impl Running {
    fn start(command: &mut Command) -> Self {
        let child = command.args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        Running(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn put(at: &Path, content: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, content).unwrap();
}

fn read_only(path: &Path) {
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(path, permissions).unwrap();
}

fn long_file(under: &Path) -> PathBuf {
    let file = under.join("a".repeat(90)).join("b".repeat(90)).join("c".repeat(90)).join("f");
    put(&file, "long");
    assert!(file.as_os_str().len() > 260);
    file
}

#[test]
fn a_free_folder_is_not_held_and_any_open_file_in_it_is() {
    let _turn = turn();
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path().join("t");
    let file = t.join("a/b/f");
    put(&file, "x");
    put(&t.join("a/ro"), "x");
    read_only(&t.join("a/ro"));
    assert_eq!(held(&t), None);
    let aside = tmp.path().join("aside");
    for path in [&file, &t.join("a/ro")] {
        let shared = File::open(path).unwrap();
        assert_eq!(held(&t), by_me(How::OpenFile), "read, shared with all");
        assert!(std::fs::rename(&t, &aside).is_err(), "an open file holds its folder, even one that may be deleted");
        drop(shared);
        // Share read and write, not delete.
        let kept = OpenOptions::new().read(true).share_mode(3).open(path).unwrap();
        assert!(std::fs::rename(&t, &aside).is_err());
        drop(kept);
        let alone = OpenOptions::new().read(true).share_mode(0).open(path).unwrap();
        assert_eq!(held(&t), by_me(How::OpenFile), "shared with none");
        drop(alone);
    }
    let writer = OpenOptions::new().append(true).open(&file).unwrap();
    assert_eq!(held(&t), by_me(How::OpenFile), "write");
    drop(writer);
    let reader = Running::start(Command::new("ping").stdin(File::open(&file).unwrap()));
    assert_eq!(held(&t), by_ping(&reader));
    drop(reader);
    assert_eq!(held(&t), None);
}

#[test]
fn a_working_folder_deep_inside_is_found() {
    let _turn = turn();
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path().join("t");
    std::fs::create_dir_all(t.join("x/y/z")).unwrap();
    let running = Running::start(Command::new("ping").current_dir(t.join("x/y/z")));
    assert_eq!(held(&t), by_ping(&running));
    drop(running);
    assert_eq!(held(&t), None);
}

#[test]
fn a_program_running_from_inside_is_found_read_only_or_not() {
    let _turn = turn();
    for locked in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path().join("t");
        let exe = t.join("deep/runner.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        if locked {
            read_only(&exe);
        }
        let running = Running::start(Command::new(&exe).current_dir(tmp.path()));
        let found = held(&t).expect("the running program");
        assert_eq!((found.pid, found.comm.as_str()), (running.pid(), "runner"), "read only: {locked}");
        let aside = tmp.path().join("aside");
        std::fs::rename(&t, &aside).expect("Windows renames the folder of a running program");
        let again = held(&aside).expect("found under its new name");
        assert_eq!(again.pid, running.pid(), "read only: {locked}");
        drop(running);
        assert_eq!(held(&aside), None);
    }
}

#[test]
fn a_loaded_library_and_a_read_only_mapped_file_are_found() {
    let _turn = turn();
    for locked in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path().join("t");
        let library = t.join("deep/nier-probe.dll");
        std::fs::create_dir_all(library.parent().unwrap()).unwrap();
        std::fs::copy(r"C:\Windows\System32\version.dll", &library).unwrap();
        if locked {
            read_only(&library);
        }
        let wide: Vec<u16> = library.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: the name is NUL terminated.
        let loaded = unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), 0) };
        assert!(!loaded.is_null());
        assert!(held(&t).is_some(), "read only: {locked}");
        let aside = tmp.path().join("aside");
        std::fs::rename(&t, &aside).expect("Windows renames the folder of a loaded library");
        assert!(held(&aside).is_some(), "read only: {locked}");
        std::fs::rename(&aside, &t).unwrap();
        // SAFETY: the library was loaded above and nothing of it is used.
        unsafe { FreeLibrary(loaded) };
        assert_eq!(held(&t), None, "read only: {locked}");
    }
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path().join("t");
    let data = t.join("pack.idx");
    put(&data, &"x".repeat(8192));
    read_only(&data);
    let file = File::open(&data).unwrap();
    // SAFETY: the file is open; the view outlives both handles until it is unmapped below.
    let view = unsafe {
        let mapping = CreateFileMappingW(file.as_raw_handle(), null(), PAGE_READONLY, 0, 0, null());
        assert!(!mapping.is_null());
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(mapping);
        view
    };
    drop(file);
    assert!(held(&t).is_some(), "mapped, no handle left");
    // SAFETY: the view was mapped above.
    unsafe { UnmapViewOfFile(view) };
    assert_eq!(held(&t), None);
}

#[test]
fn a_link_is_never_followed() {
    let _turn = turn();
    let tmp = tempfile::tempdir().unwrap();
    let (t, outside) = (tmp.path().join("t"), tmp.path().join("outside"));
    put(&outside.join("work"), "kept");
    std::fs::create_dir_all(&t).unwrap();
    common::symlink_dir(&outside, &t.join("link"));
    let open = File::open(outside.join("work")).unwrap();
    assert_eq!(held(&t), None);
    drop(open);
    std::fs::remove_dir_all(&t).unwrap();
    assert_eq!(std::fs::read_to_string(outside.join("work")).unwrap(), "kept");
}

#[test]
fn a_path_above_260_characters_is_checked_and_removed() {
    let _turn = turn();
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path().join("t");
    let file = long_file(&t);
    assert_eq!(held(&t), None);
    let open = File::open(&file).unwrap();
    assert_eq!(held(&t), by_me(How::OpenFile));
    drop(open);
    read_only(&file);
    assert_eq!(held(&t), None, "a long read-only path");
    std::fs::remove_dir_all(&t).unwrap();
    assert!(!t.exists());
}

fn git(dir: &Path, args: &[&str]) -> String {
    let then = SystemTime::now() - Duration::from_secs(40 * 24 * 3600);
    let date = format!("@{} +0000", then.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs());
    let out = Command::new("git")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false", "-c", "core.longpaths=true"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Makes everything look `hours` old; a link is left alone and not followed.
fn age(path: &Path, hours: u64) {
    let meta = path.symlink_metadata().unwrap();
    if meta.is_symlink() {
        return;
    }
    if meta.is_dir() {
        for entry in std::fs::read_dir(path).unwrap().flatten() {
            age(&entry.path(), hours);
        }
    }
    nier::platform::files::set_dir_mtime(path, SystemTime::now() - Duration::from_secs(hours * 3600)).unwrap();
}

struct Fx {
    env: common::Env,
    main: PathBuf,
    work: PathBuf,
    outside: PathBuf,
}

async fn fixture() -> Fx {
    let env = common::env().await;
    let root = env.dir.path().to_path_buf();
    let (origin, main, outside) = (root.join("origin.git"), root.join("repos").join("app"), root.join("outside"));
    std::fs::create_dir_all(&origin).unwrap();
    std::fs::create_dir_all(&main).unwrap();
    put(&outside.join("work"), "kept");
    git(&origin, &["init", "--bare", "-q"]);
    git(&main, &["init", "-q"]);
    put(&main.join(".gitignore"), "target/\n");
    put(&main.join("a".repeat(70)).join("b".repeat(70)).join("c".repeat(70)), "long\n");
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-q", "-m", "first"]);
    git(&main, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&main, &["push", "-q", "origin", "main"]);
    git(&main, &["fetch", "-q", "origin"]);
    let work = env.state.config.scratch_dir.join("5").join("work");
    std::fs::create_dir_all(&work).unwrap();
    Fx { env, main, work, outside }
}

fn worktree(fx: &Fx, name: &str) -> PathBuf {
    let wt = fx.work.join(name);
    git(&fx.main, &["worktree", "add", "-q", "-b", name, wt.to_str().unwrap(), "origin/main"]);
    wt
}

fn old(wt: &Path) {
    age(wt, 30);
    let link = std::fs::read_to_string(wt.join(".git")).unwrap();
    let gitdir = PathBuf::from(link.strip_prefix("gitdir:").unwrap().trim());
    for p in [gitdir.join("HEAD"), gitdir.join("logs").join("HEAD"), gitdir.join("index")] {
        age(&p, 30);
    }
}

/// A build folder with a read-only file and, deeper than the dates are read, a link out of the work folder.
fn build_folder(fx: &Fx, at: &Path) {
    put(&at.join("CACHEDIR.TAG"), TAG);
    put(&at.join("debug").join("deps").join("lib.rlib"), "x");
    read_only(&at.join("debug").join("deps").join("lib.rlib"));
    common::symlink_dir(&fx.outside, &at.join("debug").join("deps").join("link"));
}

fn reason(r: &scratch_sweep::SweepReport, dir: &Path) -> String {
    r.skipped.iter().find(|s| Path::new(&s.path) == dir).map(|s| s.reason.clone()).unwrap_or_default()
}

fn outside_is_whole(fx: &Fx) {
    assert_eq!(std::fs::read_to_string(fx.outside.join("work")).unwrap(), "kept");
}

#[tokio::test]
async fn the_sweep_removes_what_is_free_and_keeps_work_and_what_is_in_use() {
    let _turn = turn();
    let fx = fixture().await;
    let merged = worktree(&fx, "done");
    build_folder(&fx, &merged.join("target"));
    let unpushed = worktree(&fx, "unpushed");
    put(&unpushed.join("b.txt"), "b\n");
    git(&unpushed, &["add", "b.txt"]);
    git(&unpushed, &["commit", "-q", "-m", "work"]);
    let uncommitted = worktree(&fx, "uncommitted");
    put(&uncommitted.join("notes.md"), "n\n");
    let busy = worktree(&fx, "busy");
    let (free, read, works) = (fx.work.join("target-free"), fx.work.join("target-read"), fx.work.join("target-cwd"));
    for t in [&free, &read, &works] {
        build_folder(&fx, t);
    }
    long_file(&free.join("debug"));
    let leftover = fx.work.join(".nier-removing-1700000000000-0");
    put(&leftover.join("debug").join("big.bin"), "x");
    for wt in [&merged, &unpushed, &uncommitted, &busy] {
        old(wt);
    }
    for t in [&free, &read, &works] {
        age(t, 5 * 24);
    }
    let reader = File::open(read.join("debug").join("deps").join("lib.rlib")).unwrap();
    let cwd = Running::start(Command::new("ping").current_dir(&works));
    let in_busy = Running::start(Command::new("ping").current_dir(&busy));
    let left = File::open(leftover.join("debug").join("big.bin")).unwrap();

    let dry = scratch_sweep::run(&fx.env.state, true).await.unwrap();
    assert!(merged.exists() && free.exists(), "{dry:?}");
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!(!merged.exists() && !free.exists(), "{r:?}");
    assert!([&unpushed, &uncommitted, &busy, &read, &works, &leftover].iter().all(|p| p.exists()), "{r:?}");
    assert_eq!((r.worktrees, r.targets, r.errors), (1, 1, 0), "{r:?}");
    let pinged = |running: &Running| format!("in use: PING pid {} (open file)", running.pid());
    let opened = format!("in use: {} pid {} (open file)", me(), std::process::id());
    assert_eq!((reason(&r, &busy), reason(&r, &works)), (pinged(&in_busy), pinged(&cwd)), "{r:?}");
    assert_eq!((reason(&r, &read), reason(&r, &leftover)), (opened.clone(), opened), "{r:?}");
    assert_eq!(reason(&r, &unpushed), "commits not merged into main", "{r:?}");
    assert_eq!(reason(&r, &uncommitted), "uncommitted changes", "{r:?}");
    outside_is_whole(&fx);
    let listed = git(&fx.main, &["worktree", "list"]);
    assert!(!listed.contains("work/done") && listed.contains("work/busy"), "{listed}");
    assert!(git(&fx.main, &["branch", "--list", "done"]).contains("done"));
    assert!(std::fs::read_dir(&fx.work).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".nier-removing-")).count() == 1);

    drop((reader, cwd, in_busy, left));
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!([&busy, &read, &works, &leftover].iter().all(|p| !p.exists()), "{r:?}");
    assert!(unpushed.join("b.txt").exists() && uncommitted.join("notes.md").exists());
    assert_eq!((r.worktrees, r.targets, r.errors), (1, 3, 0), "{r:?}");
    outside_is_whole(&fx);
}

#[tokio::test]
async fn while_a_cargo_process_runs_everything_is_kept() {
    let _turn = turn_alone();
    let fx = fixture().await;
    let merged = worktree(&fx, "done");
    old(&merged);
    let free = fx.work.join("target-free");
    build_folder(&fx, &free);
    age(&free, 5 * 24);
    let cargo = fx.env.dir.path().join("bin").join("cargo.exe");
    std::fs::create_dir_all(cargo.parent().unwrap()).unwrap();
    std::fs::copy(std::env::var_os("ComSpec").unwrap(), &cargo).unwrap();
    let mut building = Command::new(&cargo).args(["/d", "/c", "pause"]).current_dir(cargo.parent().unwrap()).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let pid = building.id();
    let r = scratch_sweep::run(&fx.env.state, false).await;
    let found = held(&free);
    building.kill().unwrap();
    building.wait().unwrap();
    let r = r.unwrap();
    assert_eq!(found, Some(Holder { pid, comm: "cargo".into(), how: How::Running }));
    assert_eq!((r.worktrees, r.targets, r.errors), (0, 0, 0), "{r:?}");
    for dir in [&merged, &free] {
        assert_eq!(reason(&r, dir), format!("in use: cargo pid {pid} (running)"), "{r:?}");
    }
    assert!(merged.exists() && free.exists());
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.targets, r.errors), (1, 1, 0), "{r:?}");
}

#[tokio::test]
async fn what_the_check_costs_on_a_large_build_folder() {
    let _turn = turn_alone();
    let fx = fixture().await;
    let t = fx.work.join("target");
    put(&t.join("CACHEDIR.TAG"), TAG);
    for n in 0..100 {
        let dir = t.join("debug").join("deps").join(format!("d{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..200 {
            std::fs::write(dir.join(format!("f{f}.o")), [0u8; 512]).unwrap();
        }
    }
    age(&t, 5 * 24);
    let mut log = std::io::stderr();
    for pass in ["first", "second"] {
        let at = Instant::now();
        assert_eq!(held(&t), None);
        writeln!(log, "COST {pass} check of 20000 files: {:?}", at.elapsed()).unwrap();
    }
    let at = Instant::now();
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    writeln!(log, "COST whole sweep that removes them: {:?}", at.elapsed()).unwrap();
    assert_eq!((r.targets, r.errors), (1, 0), "{r:?}");
    assert!(!t.exists());
}
