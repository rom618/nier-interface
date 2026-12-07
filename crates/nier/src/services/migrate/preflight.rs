use crate::AppState;
use crate::db::workers;
use crate::error::ServiceResult;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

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

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub name: String,
    pub detail: String,
    pub ok: bool,
}

impl Check {
    fn new(name: &str, detail: impl Into<String>, ok: bool) -> Self {
        Self { name: name.to_string(), detail: detail.into(), ok }
    }

    pub fn line(&self) -> String {
        format!("CHECK {:.<28} {}{}", format!("{} ", self.name), self.detail, if self.ok { "" } else { "  FAILED" })
    }
}

pub async fn http_answers(addr: &str) -> bool {
    let connect = tokio::net::TcpStream::connect(addr);
    matches!(tokio::time::timeout(std::time::Duration::from_secs(2), connect).await, Ok(Ok(_)))
}

pub fn processes_in(procs: &[ProcInfo], dir: &Path, own_pid: u32) -> Vec<ProcInfo> {
    procs.iter().filter(|p| p.pid != own_pid && p.cwd.starts_with(dir)).cloned().collect()
}

pub fn claude_processes(procs: &[ProcInfo], own_pid: u32) -> Vec<ProcInfo> {
    procs.iter().filter(|p| p.pid != own_pid && p.comm == "claude").cloned().collect()
}

pub fn nier_tmux(sessions: &[String]) -> Vec<String> {
    sessions.iter().filter(|s| s.starts_with("nier-")).cloned().collect()
}

fn nearest_existing(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|a| a.exists()).map(Path::to_path_buf)
}

pub fn same_device(a: &Path, b: &Path) -> Option<bool> {
    let a = std::fs::metadata(nearest_existing(a)?).ok()?.dev();
    let b = std::fs::metadata(nearest_existing(b)?).ok()?.dev();
    Some(a == b)
}

pub async fn run(state: &AppState, procs: &dyn ProcessLister, own_pid: u32) -> ServiceResult<Vec<Check>> {
    let cfg = &state.config;
    let mut checks = Vec::new();
    let answers = http_answers(&cfg.http_addr).await;
    checks.push(Check::new("service stopped", if answers { format!("something answers on {}", cfg.http_addr) } else { "ok".into() }, !answers));
    let live = workers::all_live(&state.pool).await?;
    checks.push(Check::new("live workers", live.len().to_string(), live.is_empty()));
    let tmux = nier_tmux(&procs.tmux_sessions());
    checks.push(Check::new("tmux nier-* sessions", if tmux.is_empty() { "none".into() } else { tmux.join(" ") }, tmux.is_empty()));
    let all = procs.processes();
    let claude = claude_processes(&all, own_pid);
    let mut c = Check::new("claude processes", if claude.is_empty() { "none".into() } else { format!("{} (they may rewrite {})", claude.len(), cfg.claude_json_path.display()) }, claude.is_empty());
    for p in &claude {
        c.detail.push_str(&format!("\n  pid {} {} cwd {}", p.pid, p.comm, p.cwd.display()));
    }
    checks.push(c);
    let busy = processes_in(&all, &cfg.legacy_issues_dir, own_pid);
    let label = format!("processes in {}", cfg.legacy_issues_dir.display());
    let mut c = Check::new(&label, if busy.is_empty() { "none".into() } else { busy.len().to_string() }, busy.is_empty());
    for p in &busy {
        c.detail.push_str(&format!("\n  pid {} {} cwd {}", p.pid, p.comm, p.cwd.display()));
    }
    checks.push(c);
    let same = if cfg.legacy_issues_dir.exists() { same_device(&cfg.legacy_issues_dir, &cfg.topics_dir) } else { Some(true) };
    checks.push(Check::new("same filesystem", match same { Some(true) => "ok", Some(false) => "legacy dir and topics dir are on different filesystems", None => "cannot stat" }, same == Some(true)));
    let scratch_same = if cfg.legacy_issues_dir.exists() { same_device(&cfg.legacy_issues_dir, &cfg.scratch_dir).zip(same_device(&cfg.topics_dir, &cfg.scratch_dir)).map(|(a, b)| a && b) } else { Some(true) };
    checks.push(Check::new("same filesystem (scratch)", match scratch_same { Some(true) => "ok", Some(false) => "the scratch dir and the legacy or topics dir are on different filesystems", None => "cannot stat" }, scratch_same == Some(true)));
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_processes_under_the_dir_except_self() {
        let procs = vec![
            ProcInfo { pid: 1, comm: "a".into(), cwd: PathBuf::from("/h/claude/issues/x") },
            ProcInfo { pid: 2, comm: "b".into(), cwd: PathBuf::from("/h/claude/issues") },
            ProcInfo { pid: 3, comm: "c".into(), cwd: PathBuf::from("/h/claude/issues2") },
            ProcInfo { pid: 4, comm: "me".into(), cwd: PathBuf::from("/h/claude/issues/y") },
        ];
        let found = processes_in(&procs, Path::new("/h/claude/issues"), 4);
        assert_eq!(found.iter().map(|p| p.pid).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn claude_processes_are_found_anywhere_except_self() {
        let procs = vec![
            ProcInfo { pid: 1, comm: "claude".into(), cwd: PathBuf::from("/elsewhere") },
            ProcInfo { pid: 2, comm: "node".into(), cwd: PathBuf::from("/h") },
            ProcInfo { pid: 3, comm: "claude".into(), cwd: PathBuf::from("/h") },
        ];
        assert_eq!(claude_processes(&procs, 3).iter().map(|p| p.pid).collect::<Vec<_>>(), vec![1]);
    }

    #[test]
    fn tmux_filter_takes_nier_and_pi_sessions() {
        let s = vec!["nier-3".to_string(), "nier-pi-4".to_string(), "work".to_string()];
        assert_eq!(nier_tmux(&s), vec!["nier-3", "nier-pi-4"]);
    }

    #[test]
    fn check_line_format() {
        let c = Check::new("live workers", "0", true);
        assert!(c.line().starts_with("CHECK live workers "));
        assert!(c.line().ends_with(" 0"));
        assert!(Check::new("x", "bad", false).line().ends_with("FAILED"));
    }

    #[test]
    fn same_device_walks_up_to_an_existing_parent() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(same_device(d.path(), &d.path().join("a/b/c")), Some(true));
    }
}
