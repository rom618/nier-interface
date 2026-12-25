use super::not_built;
use std::convert::Infallible;
use std::io;
use std::path::Path;

pub type Stream = tokio::io::DuplexStream;

pub struct Listener(Infallible);

impl axum::serve::Listener for Listener {
    type Io = Stream;
    type Addr = ();

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.0 {}
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        match self.0 {}
    }
}

pub fn bind(_: &Path) -> anyhow::Result<Listener> {
    Err(not_built("ipc::bind").into())
}

pub async fn connect(_: &Path) -> io::Result<Stream> {
    Err(not_built("ipc::connect"))
}
