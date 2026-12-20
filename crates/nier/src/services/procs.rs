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

pub fn claude_processes(procs: &[ProcInfo], own_pid: u32) -> Vec<ProcInfo> {
    procs.iter().filter(|p| p.pid != own_pid && p.comm == "claude").cloned().collect()
}
