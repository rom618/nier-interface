use crate::platform::proc;
pub use crate::platform::proc::{Proc as ProcInfo, start_time};

pub trait ProcessLister: Send + Sync {
    fn processes(&self) -> Vec<ProcInfo>;
    fn tmux_sessions(&self) -> Vec<String>;
}

pub struct ProcFs;

impl ProcessLister for ProcFs {
    fn processes(&self) -> Vec<ProcInfo> {
        proc::list_own()
    }

    #[cfg(windows)]
    fn tmux_sessions(&self) -> Vec<String> {
        use crate::platform::{term::client, term_wire::Request};
        client::call(&Request::ListSessions).ok().and_then(|r| r.names).unwrap_or_default()
    }

    #[cfg(unix)]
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
