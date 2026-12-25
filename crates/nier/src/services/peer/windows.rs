use super::{PeerJudge, ProcPeer, Verdict};
use std::net::SocketAddr;

impl PeerJudge for ProcPeer {
    fn judge(&self, _: SocketAddr, _: SocketAddr) -> Verdict {
        Verdict::Unknown(crate::platform::not_built("peer check").to_string())
    }
}
