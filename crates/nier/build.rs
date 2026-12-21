use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=NIER_BUILD_ID");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    let id = std::env::var("NIER_BUILD_ID").ok().filter(|v| !v.is_empty()).or_else(git_id).unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=NIER_BUILD_ID={id}");
    println!("cargo:rerun-if-env-changed=NIER_BUILD_TIME");
    let time = std::env::var("NIER_BUILD_TIME").ok().filter(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit())).or_else(git_time).unwrap_or_else(|| "0".to_string());
    println!("cargo:rustc-env=NIER_BUILD_TIME={time}");
}

fn git_time() -> Option<String> {
    let out = Command::new("git").args(["log", "-1", "--format=%ct", "HEAD"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|v| !v.is_empty())
}

fn git_id() -> Option<String> {
    let out = Command::new("git").args(["rev-parse", "--short=12", "HEAD"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|v| !v.is_empty())
}
