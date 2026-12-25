use crate::AppState;
use crate::config::LaposteConfig;
use std::path::Path;

pub(super) const UNAVAILABLE: &str = "La Poste is not available in Nier on Windows yet";

/// The La Poste setting where this system can run it; on Windows the status says why it stays off.
pub(super) fn usable(state: &AppState) -> Option<LaposteConfig> {
    if cfg!(windows) {
        state.laposte.set_status("off", Some(UNAVAILABLE.into()));
        return None;
    }
    state.config.laposte.clone()
}

#[cfg(unix)]
pub(super) async fn open(path: &Path) -> std::io::Result<(tokio::net::unix::OwnedReadHalf, tokio::net::unix::OwnedWriteHalf)> {
    Ok(tokio::net::UnixStream::connect(path).await?.into_split())
}

#[cfg(windows)]
pub(super) async fn open(_: &Path) -> std::io::Result<(tokio::io::Empty, tokio::io::Sink)> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, UNAVAILABLE))
}
