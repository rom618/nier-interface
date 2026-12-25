use super::{PeerJudge, ProcPeer, Verdict};
use crate::platform::proc::start_time;
use crate::platform::term::client;
use crate::platform::term_wire::{Request, Response};
use std::io;
use std::mem::size_of;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCP6ROW_OWNER_MODULE, MIB_TCP6TABLE_OWNER_MODULE, MIB_TCPROW_OWNER_MODULE, MIB_TCPTABLE_OWNER_MODULE, TCP_TABLE_OWNER_MODULE_ALL};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

/// An honest host answers `owns` at once; a request must not wait long for one that does not.
const HOST_WAIT: Duration = Duration::from_secs(5);
/// The table may grow between the call that sizes it and the one that reads it.
const TABLE_TRIES: usize = 8;

struct Row {
    local: SocketAddr,
    remote: SocketAddr,
    pid: u32,
    /// When the connection was made, on the clock of the process start times.
    since: u64,
}

fn canonical(a: SocketAddr) -> SocketAddr {
    SocketAddr::new(a.ip().to_canonical(), a.port())
}

/// The kernel's table of one address family, in words so that its rows are aligned.
fn table(family: u16) -> io::Result<Vec<u64>> {
    let mut buffer: Vec<u64> = Vec::new();
    for _ in 0..TABLE_TRIES {
        let mut size = (buffer.len() * size_of::<u64>()) as u32;
        let into = if buffer.is_empty() { std::ptr::null_mut() } else { buffer.as_mut_ptr().cast() };
        // SAFETY: `into` is null or holds `size` bytes.
        match unsafe { GetExtendedTcpTable(into, &mut size, 0, u32::from(family), TCP_TABLE_OWNER_MODULE_ALL, 0) } {
            0 if !buffer.is_empty() => return Ok(buffer),
            0 | ERROR_INSUFFICIENT_BUFFER => buffer = vec![0; (size as usize).div_ceil(size_of::<u64>()) + 64],
            code => return Err(io::Error::from_raw_os_error(code as i32)),
        }
    }
    Err(io::Error::other("the TCP table keeps growing"))
}

/// The port is in network order in the low half.
fn address(ip: IpAddr, port: u32) -> SocketAddr {
    canonical(SocketAddr::new(ip, u16::from_be(port as u16)))
}

fn v4_rows(buffer: &[u64]) -> Vec<Row> {
    let table = buffer.as_ptr().cast::<MIB_TCPTABLE_OWNER_MODULE>();
    // SAFETY: the call filled the count and that many rows after it.
    let rows = unsafe { std::slice::from_raw_parts((&raw const (*table).table).cast::<MIB_TCPROW_OWNER_MODULE>(), (*table).dwNumEntries as usize) };
    let ip = |a: u32| IpAddr::V4(Ipv4Addr::from(a.to_ne_bytes()));
    rows.iter().map(|r| Row { local: address(ip(r.dwLocalAddr), r.dwLocalPort), remote: address(ip(r.dwRemoteAddr), r.dwRemotePort), pid: r.dwOwningPid, since: r.liCreateTimestamp as u64 }).collect()
}

fn v6_rows(buffer: &[u64]) -> Vec<Row> {
    let table = buffer.as_ptr().cast::<MIB_TCP6TABLE_OWNER_MODULE>();
    // SAFETY: as for the IPv4 table.
    let rows = unsafe { std::slice::from_raw_parts((&raw const (*table).table).cast::<MIB_TCP6ROW_OWNER_MODULE>(), (*table).dwNumEntries as usize) };
    let ip = |a: [u8; 16]| IpAddr::V6(Ipv6Addr::from(a));
    rows.iter().map(|r| Row { local: address(ip(r.ucLocalAddr), r.dwLocalPort), remote: address(ip(r.ucRemoteAddr), r.dwRemotePort), pid: r.dwOwningPid, since: r.liCreateTimestamp as u64 }).collect()
}

/// What the host says of the process that made the connection.
fn verdict_of(answer: Response, row: &Row) -> Verdict {
    let pid = row.pid;
    if !answer.ok {
        return Verdict::Unknown(format!("the terminal host cannot tell whose process {pid} is: {}", answer.error.unwrap_or_default()));
    }
    match answer.session {
        Some(Some(_)) => Verdict::Agent { pid, pane_comm: answer.comm.unwrap_or_default() },
        // A process started after the connection was made only took the identifier of the one that made it.
        Some(None) if start_time(pid).is_some_and(|started| started <= row.since) => Verdict::NotAgent,
        Some(None) => Verdict::Unknown(format!("process {pid} is not the one that made the connection, or is gone")),
        None => Verdict::Unknown(format!("the terminal host did not say whose process {pid} is")),
    }
}

fn owner(row: &Row) -> Verdict {
    let request = Request::Owns { pid: row.pid };
    match client::host_suffix().and_then(|suffix| client::call_within(&suffix, &request, HOST_WAIT)) {
        Ok(answer) => verdict_of(answer, row),
        // No host, so no session and no agent.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Verdict::NotAgent,
        Err(e) => Verdict::Unknown(format!("the terminal host did not say whose process {} is: {e}", row.pid)),
    }
}

fn lookup(remote: SocketAddr, local: SocketAddr) -> io::Result<Verdict> {
    let (remote, local) = (canonical(remote), canonical(local));
    let mut rows = v4_rows(&table(AF_INET)?);
    rows.extend(v6_rows(&table(AF_INET6)?));
    if let Some(row) = rows.iter().find(|r| r.local == remote && r.remote == local) {
        return Ok(owner(row));
    }
    let ours = remote.ip().is_loopback() || rows.iter().any(|r| r.local.ip() == remote.ip());
    Ok(if ours { Verdict::Unknown(format!("no socket of {remote} found in the kernel tables")) } else { Verdict::Remote })
}

impl PeerJudge for ProcPeer {
    fn judge(&self, remote: SocketAddr, local: SocketAddr) -> Verdict {
        lookup(remote, local).unwrap_or_else(|e| Verdict::Unknown(format!("cannot read the TCP table: {e}")))
    }
}
