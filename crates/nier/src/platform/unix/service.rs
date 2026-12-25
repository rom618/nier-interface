use std::process::Command;

pub fn default_bin() -> String {
    "systemctl".into()
}

pub fn command(bin: &str, args: &[&str]) -> Command {
    let mut command = Command::new(bin);
    command.arg("--user").args(args);
    command
}
