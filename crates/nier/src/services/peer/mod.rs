use axum::extract::connect_info::Connected;
use axum::serve::IncomingStream;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::OnceCell;

#[cfg(unix)]
mod procfs;
#[cfg(unix)]
pub use procfs::{PeerProcs, judge};
#[cfg(windows)]
mod windows;

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    NotAgent,
    Remote,
    Agent { pid: u32, pane_comm: String },
    Unknown(String),
}

pub trait PeerJudge: Send + Sync {
    fn judge(&self, remote: SocketAddr, local: SocketAddr) -> Verdict;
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

    pub async fn verdict(&self, procs: Arc<dyn PeerJudge>) -> Verdict {
        self.verdict
            .get_or_init(|| async {
                let Some(local) = self.local else { return Verdict::Unknown("the local address of the connection is unreadable".into()) };
                let remote = self.remote;
                match tokio::task::spawn_blocking(move || procs.judge(remote, local)).await {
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
