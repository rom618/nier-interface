#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    std::process::exit(nier::cli::win::supervisor::main());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("nierw: Windows only, systemd does this elsewhere");
    std::process::exit(1);
}
