#![cfg(unix)]
use nier::services::proc_use::{self, How};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn a_real_process_with_its_cwd_inside_a_folder_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let scope = dir.path().canonicalize().unwrap();
    let target = scope.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let mut child = Command::new("sleep").arg("60").current_dir(&target).spawn().unwrap();
    let found = proc_use::holders(Path::new("/proc"), &scope, std::slice::from_ref(&target)).unwrap().held;
    child.kill().unwrap();
    child.wait().unwrap();
    let holder = found.get(&target).expect("the sleep process");
    assert_eq!((holder.pid, holder.comm.as_str(), holder.how), (child.id(), "sleep", How::Cwd));
}

#[test]
fn a_real_process_that_only_maps_a_file_of_a_folder_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let scope = dir.path().canonicalize().unwrap();
    let target = scope.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let library = target.join("preloaded.so");
    let zlib = ["/lib/x86_64-linux-gnu/libz.so.1", "/usr/lib64/libz.so.1", "/usr/lib/libz.so.1"].into_iter().find(|p| Path::new(p).exists()).unwrap();
    std::fs::copy(zlib, &library).unwrap();
    let mut child = Command::new("sleep").arg("60").env("LD_PRELOAD", &library).spawn().unwrap();
    let start = Instant::now();
    let holder = loop {
        let found = proc_use::holders(Path::new("/proc"), &scope, std::slice::from_ref(&target)).unwrap().held;
        if found.contains_key(&target) || start.elapsed() > Duration::from_secs(10) {
            break found.get(&target).cloned();
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(holder.map(|h| (h.pid, h.how)), Some((child.id(), How::Map)));
}
