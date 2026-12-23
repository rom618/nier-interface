use nier::services::proc_use::{self, How};
use std::path::Path;
use std::process::Command;

#[test]
fn a_real_process_with_its_cwd_inside_a_folder_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let scope = dir.path().canonicalize().unwrap();
    let target = scope.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let mut child = Command::new("sleep").arg("60").current_dir(&target).spawn().unwrap();
    let found = proc_use::holders(Path::new("/proc"), &scope, std::slice::from_ref(&target)).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    let holder = found.get(&target).expect("the sleep process");
    assert_eq!((holder.pid, holder.comm.as_str(), holder.how), (child.id(), "sleep", How::Cwd));
}
