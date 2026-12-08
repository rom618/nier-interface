use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).map(|e| e.unwrap().path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=NIER_BUILD_ID");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    let id = std::env::var("NIER_BUILD_ID").ok().filter(|v| !v.is_empty()).or_else(git_id).unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=NIER_BUILD_ID={id}");

    let mods = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods").canonicalize().expect("mods/ next to the workspace");
    println!("cargo:rerun-if-changed={}", mods.display());
    let mut files = Vec::new();
    walk(&mods, &mut files);
    let mut code = String::from("pub static BUNDLED_MODS: &[(&str, &[u8], bool)] = &[\n");
    for f in &files {
        let rel = f.strip_prefix(&mods).unwrap().to_str().expect("utf-8 path");
        let exec = std::fs::metadata(f).unwrap().permissions().mode() & 0o111 != 0;
        code.push_str(&format!("    ({rel:?}, include_bytes!({:?}), {exec}),\n", f.to_str().unwrap()));
    }
    code.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("bundled_mods.rs"), code).unwrap();
}

fn git_id() -> Option<String> {
    let out = Command::new("git").args(["rev-parse", "--short=12", "HEAD"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|v| !v.is_empty())
}
