use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct ProcInfo {
    pub pid: u32,
    pub comm: String,
    pub cwd: PathBuf,
}

pub trait ProcessLister: Send + Sync {
    fn processes(&self) -> Vec<ProcInfo>;
    fn tmux_sessions(&self) -> Vec<String>;
}

pub struct ProcFs;

impl ProcessLister for ProcFs {
    fn processes(&self) -> Vec<ProcInfo> {
        let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
        let Ok(rd) = std::fs::read_dir("/proc") else { return Vec::new() };
        let mut out = Vec::new();
        for e in rd.filter_map(|e| e.ok()) {
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            if me.is_some() && e.metadata().map(|m| m.uid()).ok() != me {
                continue;
            }
            let Ok(cwd) = std::fs::read_link(e.path().join("cwd")) else { continue };
            let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default().trim().to_string();
            out.push(ProcInfo { pid, comm, cwd });
        }
        out
    }

    fn tmux_sessions(&self) -> Vec<String> {
        let Ok(o) = std::process::Command::new("tmux").args(crate::engine::claude_code::tmux::server_args(crate::engine::claude_code::tmux::list_sessions())).output() else { return Vec::new() };
        if !o.status.success() {
            return Vec::new();
        }
        String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect()
    }
}

pub fn start_time(pid: u32) -> Option<u64> {
    live_start(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

fn live_start(stat: &str) -> Option<u64> {
    let mut fields = stat.rsplit_once(')')?.1.split_ascii_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

pub fn claude_processes(procs: &[ProcInfo], own_pid: u32) -> Vec<ProcInfo> {
    procs.iter().filter(|p| p.pid != own_pid && p.comm == "claude").cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_time_is_field_22_and_a_dead_process_has_none() {
        let rest = "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 424242 20";
        assert_eq!(live_start(&format!("77 (a ) b) S {rest}")), Some(424242));
        assert_eq!(live_start(&format!("77 (bash) Z {rest}")), None);
        assert_eq!(live_start("garbage"), None);
        assert!(start_time(std::process::id()).is_some());
    }
}
