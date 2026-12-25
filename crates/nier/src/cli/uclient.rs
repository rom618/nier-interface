use async_trait::async_trait;
use serde_json::Value;
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[async_trait]
pub trait InternalCaller: Send + Sync {
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> std::io::Result<(u16, Value)>;
}

pub struct SocketCaller {
    pub socket: PathBuf,
    pub token: String,
}

impl SocketCaller {
    pub fn from_env() -> std::io::Result<Self> {
        let socket = std::env::var_os("NIER_SOCKET").map(PathBuf::from).ok_or_else(|| std::io::Error::other("NIER_SOCKET is not set"))?;
        let token = std::env::var("NIER_WORKER_TOKEN").map_err(|_| std::io::Error::other("NIER_WORKER_TOKEN is not set"))?;
        Ok(Self { socket, token })
    }
}

pub fn encode_query(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = data.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(String::from_utf8_lossy(&data[..pos]).trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        let start = pos + 2;
        if data.len() < start + size {
            break;
        }
        out.extend_from_slice(&data[start..start + size]);
        data = data.get(start + size + 2..).unwrap_or(&[]);
    }
    out
}

pub fn parse_response(raw: &[u8]) -> std::io::Result<(u16, Value)> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| std::io::Error::other("no response head"))?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok()).ok_or_else(|| std::io::Error::other("no status"))?;
    let chunked = head.to_ascii_lowercase().contains("transfer-encoding: chunked");
    let body = &raw[split + 4..];
    let body = if chunked { dechunk(body) } else { body.to_vec() };
    Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

pub struct MissingEnv(pub String);

#[async_trait]
impl InternalCaller for MissingEnv {
    async fn call(
        &self,
        _method: &str,
        _path: &str,
        _body: Option<Value>,
    ) -> std::io::Result<(u16, Value)> {
        Err(std::io::Error::other(self.0.clone()))
    }
}

#[async_trait]
impl InternalCaller for SocketCaller {
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> std::io::Result<(u16, Value)> {
        let mut stream = crate::platform::ipc::connect(&self.socket).await?;
        let payload = body.map(|b| b.to_string()).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: nier\r\nX-Nier-Worker: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            self.token,
            payload.len()
        );
        stream.write_all(request.as_bytes()).await?;
        let mut raw = Vec::new();
        match stream.read_to_end(&mut raw).await {
            // A Windows pipe the server has closed can report this instead of the end of the stream.
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe && !raw.is_empty() => {}
            read => {
                read?;
            }
        }
        parse_response(&raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_chunked_responses() {
        let plain = b"HTTP/1.1 200 OK\r\ncontent-length: 11\r\n\r\n{\"ok\":true}";
        assert_eq!(parse_response(plain).unwrap(), (200, serde_json::json!({"ok": true})));
        let chunked = b"HTTP/1.1 409 Conflict\r\ntransfer-encoding: chunked\r\n\r\n5\r\n{\"a\":\r\n3\r\n1}\n\r\n0\r\n\r\n";
        assert_eq!(parse_response(chunked).unwrap(), (409, serde_json::json!({"a": 1})));
        assert!(parse_response(b"garbage").is_err());
    }

    #[test]
    fn query_encoding() {
        assert_eq!(encode_query("a b&c"), "a%20b%26c");
    }
}
