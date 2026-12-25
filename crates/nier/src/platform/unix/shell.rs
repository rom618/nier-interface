pub use crate::platform::shared::ScriptRun;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use tokio::process::Child;

const WRAPPER: &str = r#"end=$1; shift; "$@"; code=$?; printf %s "$code" > "$end.tmp" && mv "$end.tmp" "$end""#;

pub const DISMISSED_CODE: i64 = 126;
pub const DISMISSED_LINE: &str = "Error executing command as another user: Request dismissed";

pub fn tar() -> Command {
    Command::new("tar")
}

pub fn open_file(p: &Path) -> io::Result<()> {
    let mut child = tokio::process::Command::new("xdg-open").arg(p).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

pub fn display_available() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

pub fn elevation_available() -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(rd) = std::fs::read_dir("/proc") else { return false };
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    rd.filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().chars().all(|c| c.is_ascii_digit())).any(|e| {
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
        if is_agent_comm(&comm) {
            return true;
        }
        let mine = std::fs::metadata(e.path()).map(|m| Some(m.uid()) == me).unwrap_or(false);
        mine && !is_helper_comm(&comm) && has_agent_library(&std::fs::read_to_string(e.path().join("maps")).unwrap_or_default())
    })
}

fn is_helper_comm(comm: &str) -> bool {
    matches!(comm.trim(), "pkexec" | "polkitd" | "pkcheck" | "pkaction" | "pkttyagent")
}

fn has_agent_library(maps: &str) -> bool {
    maps.lines().any(|l| l.contains("libpolkit-agent-1"))
}

fn is_agent_comm(comm: &str) -> bool {
    let comm = comm.trim().to_ascii_lowercase();
    (comm.contains("polkit") || comm.contains("policykit")) && comm != "polkitd"
}

pub fn script(run: &ScriptRun<'_>) -> io::Result<Child> {
    let mut command = tokio::process::Command::new("bash");
    command.arg("-c").arg(WRAPPER).arg("nier-script").arg(run.end);
    if run.sudo {
        command.arg(run.pkexec);
    }
    command.arg(run.script);
    if let Some(dir) = run.cwd.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    command.stdin(Stdio::null()).stdout(Stdio::from(run.log.try_clone()?)).stderr(Stdio::from(run.log.try_clone()?)).process_group(0);
    command.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_names_are_told_apart_from_the_daemon() {
        for ok in ["hyprpolkitagent\n", "polkit-gnome-au", "lxqt-policykit", "polkit-kde-auth"] {
            assert!(is_agent_comm(ok), "{ok}");
        }
        for no in ["polkitd\n", "bash", "systemd", ""] {
            assert!(!is_agent_comm(no), "{no}");
        }
    }

    #[test]
    fn a_shell_that_maps_the_polkit_agent_library_counts_as_an_agent_but_pkexec_does_not() {
        let maps = "7f00-7f01 r--p 0 00:00 0 /usr/lib/libpolkit-agent-1.so.0.0.0\n7f02-7f03 r--p 0 00:00 0 /usr/lib/libc.so.6\n";
        assert!(has_agent_library(maps));
        assert!(!has_agent_library("7f02-7f03 r--p 0 00:00 0 /usr/lib/libpolkit-gobject-1.so.0.0.0\n"));
        assert!(is_helper_comm("pkexec\n") && is_helper_comm("pkttyagent") && !is_helper_comm("qs\n"));
    }
}
