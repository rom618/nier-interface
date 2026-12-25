use std::process::Command;

pub fn default_bin() -> String {
    std::env::current_exe().map_or_else(|_| "nier.exe".into(), |exe| exe.to_string_lossy().into_owned())
}

pub fn command(bin: &str, args: &[&str]) -> Command {
    let mut command = Command::new(bin);
    command.arg("service").args(args);
    command
}
