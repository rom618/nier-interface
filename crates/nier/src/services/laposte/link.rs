use std::path::Path;

#[cfg(unix)]
pub(super) async fn open(path: &Path) -> std::io::Result<(tokio::net::unix::OwnedReadHalf, tokio::net::unix::OwnedWriteHalf)> {
    Ok(tokio::net::UnixStream::connect(path).await?.into_split())
}

#[cfg(windows)]
pub(super) async fn open(_: &Path) -> std::io::Result<(tokio::io::Empty, tokio::io::Sink)> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "La Poste is not available in Nier on Windows yet"))
}
