use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

pub const PROTO: u32 = 1;
pub const MAX_LINE: usize = 8 * 1024 * 1024;
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);

pub mod code {
    pub const PROTOCOL: i64 = 1001;
    pub const UNKNOWN_CALLER: i64 = 1002;
    pub const NO_MESSAGE: i64 = 1006;
    pub const BAD_TRANSITION: i64 = 1007;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const CLOSED: i64 = -1;
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl RpcError {
    pub fn closed() -> Self {
        RpcError { code: code::CLOSED, message: "La Poste connection closed".into() }
    }

    pub fn shape(e: impl std::fmt::Display) -> Self {
        RpcError { code: code::PROTOCOL, message: format!("unexpected La Poste answer: {e}") }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub method: String,
    pub params: Value,
}

type Waiters = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;

/// One `laposte-ipc/1` connection: JSON-RPC 2.0, one object per line; the daemon's notifications come out of the receiver.
pub struct Rpc {
    out: mpsc::UnboundedSender<String>,
    waiters: Waiters,
    next: AtomicU64,
}

#[derive(Deserialize)]
struct Incoming {
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

impl Rpc {
    pub fn start<R, W>(read: R, write: W) -> (Arc<Rpc>, mpsc::UnboundedReceiver<Notice>)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (out, mut lines) = mpsc::unbounded_channel::<String>();
        let (notices, rx) = mpsc::unbounded_channel();
        let waiters: Waiters = Arc::default();
        let rpc = Arc::new(Rpc { out, waiters: waiters.clone(), next: AtomicU64::new(1) });
        let mut write = write;
        tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                if write.write_all(line.as_bytes()).await.is_err() || write.flush().await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            let mut reader = BufReader::new(read);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match (&mut reader).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) if buf.len() > MAX_LINE => break,
                    Ok(_) => {}
                }
                let Ok(msg) = serde_json::from_slice::<Incoming>(&buf) else { continue };
                match (msg.id, msg.method) {
                    (Some(id), None) => {
                        let outcome = match msg.error {
                            Some(e) => Err(e),
                            None => Ok(msg.result.unwrap_or(Value::Null)),
                        };
                        if let Some(w) = waiters.lock().unwrap().remove(&id) {
                            let _ = w.send(outcome);
                        }
                    }
                    (None, Some(method)) => {
                        let _ = notices.send(Notice { method, params: msg.params.unwrap_or(Value::Null) });
                    }
                    _ => {}
                }
            }
            for (_, w) in waiters.lock().unwrap().drain() {
                let _ = w.send(Err(RpcError::closed()));
            }
        });
        (rpc, rx)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.waiters.lock().unwrap().insert(id, tx);
        let mut line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        line.push('\n');
        if self.out.send(line).is_err() {
            self.waiters.lock().unwrap().remove(&id);
            return Err(RpcError::closed());
        }
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => Err(RpcError::closed()),
            Err(_) => {
                self.waiters.lock().unwrap().remove(&id);
                Err(RpcError { code: code::CLOSED, message: format!("La Poste did not answer {method} in 30 s") })
            }
        }
    }

    pub async fn call_as<T: for<'de> Deserialize<'de>>(&self, method: &str, params: Value) -> Result<T, RpcError> {
        serde_json::from_value(self.call(method, params).await?).map_err(RpcError::shape)
    }

    pub fn is_closed(&self) -> bool {
        self.out.is_closed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn calls_get_their_answer_and_notifications_come_out_in_order() {
        let (client, server) = tokio::io::duplex(1 << 16);
        let (cr, cw) = tokio::io::split(client);
        let (rpc, mut notices) = Rpc::start(cr, cw);
        let (sr, mut sw) = tokio::io::split(server);
        let daemon = tokio::spawn(async move {
            let mut lines = BufReader::new(sr).lines();
            let first: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(first["method"], "hello");
            assert_eq!(first["params"]["proto"], 1);
            sw.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"popup.changed\",\"params\":{\"count\":2}}\n").await.unwrap();
            sw.write_all(format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"proto\":1}}}}\n", first["id"]).as_bytes()).await.unwrap();
            let second: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            sw.write_all(format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":1007,\"message\":\"pas encore armés\"}}}}\n", second["id"]).as_bytes()).await.unwrap();
        });
        let hello = rpc.call("hello", json!({"proto": 1, "role": "popup", "version": "x"})).await.unwrap();
        assert_eq!(hello["proto"], 1);
        let n = notices.recv().await.unwrap();
        assert_eq!((n.method.as_str(), n.params["count"].as_i64()), ("popup.changed", Some(2)));
        let err = rpc.call("popup.decide", json!({})).await.unwrap_err();
        assert_eq!(err.code, code::BAD_TRANSITION);
        daemon.await.unwrap();
        assert_eq!(rpc.call("popup.queue", json!({})).await.unwrap_err().code, code::CLOSED);
        assert!(notices.recv().await.is_none(), "the notices end with the connection");
    }
}
