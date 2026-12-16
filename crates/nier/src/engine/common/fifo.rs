use crate::engine::{EngineError, EngineResult};
use serde_json::Value;
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use tokio::net::unix::pipe;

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

    pub fn open(&self) -> std::io::Result<pipe::Sender> {
        pipe::OpenOptions::new().open_sender(&self.path)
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
