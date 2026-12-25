use crate::engine::{EngineError, EngineResult};
use serde_json::Value;
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;

pub struct Fifo {
    label: &'static str,
    path: PathBuf,
    lock: tokio::sync::Mutex<()>,
}

impl Fifo {
    pub fn new(label: &'static str, path: PathBuf) -> Self {
        Self { label, path, lock: tokio::sync::Mutex::new(()) }
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    #[cfg(unix)]
    pub fn open(&self) -> std::io::Result<tokio::net::unix::pipe::Sender> {
        tokio::net::unix::pipe::OpenOptions::new().open_sender(&self.path)
    }

    #[cfg(windows)]
    pub fn open(&self) -> std::io::Result<tokio::io::Sink> {
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, format!("{} is not available in Nier on Windows yet", self.label)))
    }

    pub async fn write(&self, message: &Value) -> EngineResult<()> {
        let mut line = message.to_string();
        line.push('\n');
        let _turn = self.lock.lock().await;
        let mut sender = self.open().map_err(|e| self.failed(e))?;
        sender.write_all(line.as_bytes()).await.map_err(|e| self.failed(e))
    }

    fn failed(&self, e: std::io::Error) -> EngineError {
        EngineError::Failed(format!("{} input {}: {e}", self.label, self.path.display()))
    }
}
