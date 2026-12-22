use crate::engine::claude_code::tmux;
use axum::extract::connect_info::Connected;
use axum::serve::IncomingStream;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::OnceCell;

const MAX_HOPS: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    NotAgent,
    Remote,
    Agent { pid: u32, pane_comm: String },
    Unknown(String),
}

pub trait PeerProcs: Send + Sync {
    fn tcp_table(&self, v6: bool) -> String;
    fn socket_owner(&self, inode: u64) -> Option<u32>;
    fn parent(&self, pid: u32) -> Option<u32>;
    fn exe_name(&self, pid: u32) -> Option<String>;
    fn cmdline(&self, pid: u32) -> Vec<String>;
    fn comm(&self, pid: u32) -> String;
}

#[derive(Clone, Debug)]
pub struct Peer {
    pub remote: SocketAddr,
    pub local: Option<SocketAddr>,
    verdict: Arc<OnceCell<Verdict>>,
}

impl Peer {
    pub fn new(remote: SocketAddr, local: Option<SocketAddr>) -> Self {
        Self { remote, local, verdict: Arc::new(OnceCell::new()) }
    }

    pub fn fixed(v: Verdict) -> Self {
        let unset = SocketAddr::from(([0, 0, 0, 0], 0));
        Self { remote: unset, local: Some(unset), verdict: Arc::new(OnceCell::new_with(Some(v))) }
    }

    pub async fn verdict(&self, procs: Arc<dyn PeerProcs>) -> Verdict {
        self.verdict
            .get_or_init(|| async {
                let Some(local) = self.local else { return Verdict::Unknown("the local address of the connection is unreadable".into()) };
                let remote = self.remote;
                match tokio::task::spawn_blocking(move || judge(procs.as_ref(), remote, local)).await {
                    Ok(v) => v,
                    Err(e) => Verdict::Unknown(format!("the lookup task failed: {e}")),
                }
            })
            .await
            .clone()
    }
}

impl Connected<IncomingStream<'_, TcpListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        Peer::new(*stream.remote_addr(), stream.io().local_addr().ok())
    }
}

pub struct ProcPeer;

fn same_uid(pid: u32) -> bool {
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    me.is_some() && std::fs::metadata(format!("/proc/{pid}")).map(|m| m.uid()).ok() == me
}

impl PeerProcs for ProcPeer {
    fn tcp_table(&self, v6: bool) -> String {
        std::fs::read_to_string(if v6 { "/proc/net/tcp6" } else { "/proc/net/tcp" }).unwrap_or_default()
    }

    fn socket_owner(&self, inode: u64) -> Option<u32> {
        let target = format!("socket:[{inode}]");
        let me = std::fs::metadata("/proc/self").ok()?.uid();
        let mut pids: Vec<(u32, std::path::PathBuf)> = std::fs::read_dir("/proc")
            .ok()?
            .filter_map(|e| e.ok())
            .filter_map(|e| Some((e.file_name().to_str()?.parse::<u32>().ok()?, e.path())))
            .collect();
        pids.sort_by_key(|p| std::cmp::Reverse(p.0));
        for (pid, path) in pids {
            if std::fs::metadata(&path).map(|m| m.uid()).ok() != Some(me) {
                continue;
            }
            let Ok(fds) = std::fs::read_dir(path.join("fd")) else { continue };
            for fd in fds.filter_map(|e| e.ok()) {
                if std::fs::read_link(fd.path()).is_ok_and(|l| l.as_os_str() == target.as_str()) {
                    return Some(pid);
                }
            }
        }
        None
    }

    fn parent(&self, pid: u32) -> Option<u32> {
        if !same_uid(pid) {
            return None;
        }
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let after = &stat[stat.rfind(')')? + 1..];
        after.split_whitespace().nth(1)?.parse().ok()
    }

    fn exe_name(&self, pid: u32) -> Option<String> {
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        let name = exe.file_name()?.to_string_lossy().into_owned();
        Some(name.trim_end_matches(" (deleted)").to_string())
    }

    fn cmdline(&self, pid: u32) -> Vec<String> {
        let raw = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        raw.split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect()
    }

    fn comm(&self, pid: u32) -> String {
        std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default().trim().to_string()
    }
}

struct Row {
    local: SocketAddr,
    remote: SocketAddr,
    inode: u64,
}

fn canonical(a: SocketAddr) -> SocketAddr {
    SocketAddr::new(a.ip().to_canonical(), a.port())
}

fn words(hex: &str) -> Option<Vec<[u8; 4]>> {
    (0..hex.len() / 8).map(|i| u32::from_str_radix(&hex[i * 8..i * 8 + 8], 16).ok().map(u32::to_le_bytes)).collect()
}

fn parse_addr(field: &str) -> Option<SocketAddr> {
    let (ip, port) = field.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let w = words(ip)?;
    let ip = match w.as_slice() {
        [a] => IpAddr::V4(Ipv4Addr::from(*a)),
        [a, b, c, d] => {
            let mut octets = [0u8; 16];
            for (i, x) in [a, b, c, d].into_iter().enumerate() {
                octets[i * 4..i * 4 + 4].copy_from_slice(x);
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    Some(canonical(SocketAddr::new(ip, port)))
}

fn rows(table: &str) -> Vec<Row> {
    table
        .lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            Some(Row { local: parse_addr(f.get(1)?)?, remote: parse_addr(f.get(2)?)?, inode: f.get(9)?.parse().ok()? })
        })
        .collect()
}

fn is_nier_tmux(procs: &dyn PeerProcs, pid: u32) -> bool {
    procs.exe_name(pid).as_deref() == Some("tmux") && procs.cmdline(pid).windows(2).any(|w| w[0] == "-L" && w[1] == tmux::SERVER)
}

pub fn judge(procs: &dyn PeerProcs, remote: SocketAddr, local: SocketAddr) -> Verdict {
    let (remote, local) = (canonical(remote), canonical(local));
    let table: Vec<Row> = rows(&procs.tcp_table(false)).into_iter().chain(rows(&procs.tcp_table(true))).collect();
    let Some(row) = table.iter().find(|r| r.local == remote && r.remote == local) else {
        let ours = remote.ip().is_loopback() || table.iter().any(|r| r.local.ip() == remote.ip());
        return if ours { Verdict::Unknown(format!("no socket of {remote} found in the kernel tables")) } else { Verdict::Remote };
    };
    let Some(peer) = procs.socket_owner(row.inode) else { return Verdict::Unknown(format!("no process of this user holds socket {}", row.inode)) };
    let mut below = peer;
    let mut at = procs.parent(peer);
    for _ in 0..MAX_HOPS {
        let Some(pid) = at.filter(|p| *p > 1) else { break };
        if is_nier_tmux(procs, pid) {
            return Verdict::Agent { pid: peer, pane_comm: procs.comm(below) };
        }
        below = pid;
        at = procs.parent(pid);
    }
    Verdict::NotAgent
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Fake {
        v4: String,
        v6: String,
        owner: Option<u32>,
        parent: HashMap<u32, u32>,
        exe: HashMap<u32, String>,
        cmd: HashMap<u32, Vec<String>>,
        comm: HashMap<u32, String>,
    }

    impl PeerProcs for Fake {
        fn tcp_table(&self, v6: bool) -> String {
            if v6 { self.v6.clone() } else { self.v4.clone() }
        }
        fn socket_owner(&self, _: u64) -> Option<u32> {
            self.owner
        }
        fn parent(&self, pid: u32) -> Option<u32> {
            self.parent.get(&pid).copied()
        }
        fn exe_name(&self, pid: u32) -> Option<String> {
            self.exe.get(&pid).cloned()
        }
        fn cmdline(&self, pid: u32) -> Vec<String> {
            self.cmd.get(&pid).cloned().unwrap_or_default()
        }
        fn comm(&self, pid: u32) -> String {
            self.comm.get(&pid).cloned().unwrap_or_default()
        }
    }

    const HEADER: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";

    fn line(local: &str, remote: &str, inode: u64) -> String {
        format!("   0: {local} {remote} 01 00000000:00000000 00:00000000 00000000  1000        0 {inode} 1 0000000000000000 20 4 30 10 -1\n")
    }

    fn v4_table() -> String {
        format!("{HEADER}{}", line("0100007F:C350", "0100007F:1CAC", 4242))
    }

    fn addrs() -> (SocketAddr, SocketAddr) {
        ("127.0.0.1:50000".parse().unwrap(), "127.0.0.1:7340".parse().unwrap())
    }

    fn chain(server: &[&str]) -> Fake {
        let mut f = Fake { v4: v4_table(), owner: Some(10), ..Fake::default() };
        for (pid, parent, exe, comm) in [(10, 20, "curl", "curl"), (20, 30, "bash", "bash"), (30, 40, "claude", "claude"), (40, 1, "tmux", "tmux: server")] {
            f.parent.insert(pid, parent);
            f.exe.insert(pid, exe.into());
            f.comm.insert(pid, comm.into());
        }
        f.cmd.insert(40, server.iter().map(|s| s.to_string()).collect());
        f
    }

    #[test]
    fn a_curl_under_nier_tmux_is_an_agent() {
        let (p, l) = addrs();
        let f = chain(&["/usr/bin/tmux", "-L", "nier", "new-session", "-d", "-s", "keep"]);
        assert_eq!(judge(&f, p, l), Verdict::Agent { pid: 10, pane_comm: "claude".into() });
    }

    #[test]
    fn other_tmux_servers_are_not_agents() {
        let (p, l) = addrs();
        assert_eq!(judge(&chain(&["tmux", "new", "-s", "x"]), p, l), Verdict::NotAgent);
        assert_eq!(judge(&chain(&["tmux", "-L", "other", "new"]), p, l), Verdict::NotAgent);
    }

    #[test]
    fn tables_parse_ipv4_ipv6_and_mapped_lines() {
        let a = parse_addr("0100007F:C350").unwrap();
        assert_eq!(a, "127.0.0.1:50000".parse().unwrap());
        let b = parse_addr("00000000000000000000000001000000:1CAC").unwrap();
        assert_eq!(b, "[::1]:7340".parse().unwrap());
        let c = parse_addr("0000000000000000FFFF00000100007F:1CAC").unwrap();
        assert_eq!(c, "127.0.0.1:7340".parse().unwrap());
        let r = rows(&format!("{HEADER}{}", line("00000000000000000000000001000000:C350", "00000000000000000000000001000000:1CAC", 7)));
        assert_eq!((r[0].local, r[0].remote, r[0].inode), ("[::1]:50000".parse().unwrap(), "[::1]:7340".parse().unwrap(), 7));
    }

    #[test]
    fn a_mapped_peer_is_found_in_the_ipv6_table() {
        let mut f = chain(&["tmux", "-L", "nier"]);
        f.v4.clear();
        f.v6 = format!("{HEADER}{}", line("0000000000000000FFFF00000100007F:C350", "0000000000000000FFFF00000100007F:1CAC", 4242));
        let (p, l) = addrs();
        assert!(matches!(judge(&f, p, l), Verdict::Agent { .. }));
    }

    #[test]
    fn a_missing_socket_is_unknown_for_this_machine_and_remote_otherwise() {
        let (p, l) = addrs();
        let f = Fake { v4: format!("{HEADER}{}", line("0100007F:C351", "0100007F:1CAC", 1)), ..Fake::default() };
        assert!(matches!(judge(&f, p, l), Verdict::Unknown(_)));
        let far: SocketAddr = "192.0.2.9:40000".parse().unwrap();
        assert_eq!(judge(&f, far, "192.0.2.1:7340".parse().unwrap()), Verdict::Remote);
    }

    #[test]
    fn a_parent_loop_and_a_deep_chain_stop_at_the_hop_limit() {
        let (p, l) = addrs();
        let mut f = Fake { v4: v4_table(), owner: Some(10), ..Fake::default() };
        f.parent.insert(10, 20);
        f.parent.insert(20, 10);
        assert_eq!(judge(&f, p, l), Verdict::NotAgent);
        let mut deep = Fake { v4: v4_table(), owner: Some(100), ..Fake::default() };
        for pid in 100..300u32 {
            deep.parent.insert(pid, pid + 1);
        }
        deep.exe.insert(250, "tmux".into());
        deep.cmd.insert(250, vec!["tmux".into(), "-L".into(), "nier".into()]);
        assert_eq!(judge(&deep, p, l), Verdict::NotAgent);
    }
}
