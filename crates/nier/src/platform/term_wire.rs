use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use std::io;

pub const PROTOCOL: u32 = 1;
/// Longest line on the pipe, newline included.
pub const MAX_LINE: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    NewSession { name: String, cwd: String, cols: u16, rows: u16, env: Vec<(String, String)>, argv: Vec<String> },
    HasSession { name: String },
    KillSession { name: String },
    ListSessions,
    Capture { name: String, history: u32 },
    Input { name: String, hex: String },
    Paste { name: String, text: String },
    Owns { pid: u32 },
    Info,
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NoSession,
    Exists,
    Spawn,
    NotEmpty,
    Denied,
    BadRequest,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Console {
    Bundled,
    System,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<ErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// `Some(None)` is the `"session":null` of an `owns` answer for a process outside every session.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub session: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proto: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<Console>,
}

fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

impl Response {
    pub fn done() -> Self {
        Self { ok: true, ..Self::default() }
    }

    pub fn failed(code: ErrorCode, error: impl Into<String>) -> Self {
        Self { code: Some(code), error: Some(error.into()), ..Self::default() }
    }
}

pub fn encode<T: Serialize>(message: &T) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    within_limit(line.len())?;
    Ok(line)
}

pub fn decode<T: DeserializeOwned>(line: &[u8]) -> io::Result<T> {
    within_limit(line.len())?;
    Ok(serde_json::from_slice(line)?)
}

fn within_limit(len: usize) -> io::Result<()> {
    if len > MAX_LINE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("terminal host message of {len} bytes is over the {MAX_LINE} limit")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/term_wire_v1.jsonl");

    fn s(v: &str) -> String {
        v.to_string()
    }

    fn requests() -> Vec<Request> {
        let name = || s("nier-1");
        vec![
            Request::NewSession { name: name(), cwd: s("C:\\Users\\a b"), cols: 200, rows: 50, env: vec![(s("K"), s("v=1"))], argv: vec![s("prog.exe"), s("--tools"), s("")] },
            Request::HasSession { name: name() },
            Request::KillSession { name: name() },
            Request::ListSessions,
            Request::Capture { name: name(), history: 500 },
            Request::Input { name: name(), hex: s("1b5b41") },
            Request::Paste { name: name(), text: s("é \"x\"\n❯") },
            Request::Owns { pid: 42 },
            Request::Info,
            Request::Shutdown,
        ]
    }

    fn responses() -> Vec<Response> {
        vec![
            Response::done(),
            Response { pid: Some(42), ..Response::done() },
            Response { alive: Some(false), ..Response::done() },
            Response { names: Some(vec![s("nier-1"), s("nier-2")]), ..Response::done() },
            Response { text: Some(s("❯ \n──")), ..Response::done() },
            Response { session: Some(Some(s("nier-1"))), comm: Some(s("prog")), ..Response::done() },
            Response { session: Some(None), ..Response::done() },
            Response { proto: Some(PROTOCOL), build: Some(s("abc")), sessions: Some(0), console: Some(Console::Bundled), ..Response::done() },
            Response { console: Some(Console::System), ..Response::done() },
            Response::failed(ErrorCode::NoSession, "no session nier-1"),
            Response::failed(ErrorCode::Exists, "x"),
            Response::failed(ErrorCode::Spawn, "x"),
            Response::failed(ErrorCode::NotEmpty, "x"),
            Response::failed(ErrorCode::Denied, "x"),
            Response::failed(ErrorCode::BadRequest, "x"),
            Response::failed(ErrorCode::Unsupported, "x"),
        ]
    }

    #[test]
    fn the_wire_json_is_frozen() {
        let mut lines = FIXTURE.split_inclusive('\n');
        for request in requests() {
            let line = lines.next().unwrap();
            assert_eq!(String::from_utf8(encode(&request).unwrap()).unwrap(), line);
            assert_eq!(decode::<Request>(line.as_bytes()).unwrap(), request);
        }
        for response in responses() {
            let line = lines.next().unwrap();
            assert_eq!(String::from_utf8(encode(&response).unwrap()).unwrap(), line);
            assert_eq!(decode::<Response>(line.as_bytes()).unwrap(), response);
        }
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        assert_eq!(decode::<Request>(br#"{"op":"has_session","name":"a","later":1}"#).unwrap(), Request::HasSession { name: s("a") });
        assert_eq!(decode::<Response>(br#"{"ok":true,"later":[1]}"#).unwrap(), Response::done());
    }

    #[test]
    fn a_line_over_the_limit_is_refused_both_ways() {
        let paste = |len: usize| Request::Paste { name: s("a"), text: "x".repeat(len) };
        let overhead = encode(&paste(0)).unwrap().len();
        assert_eq!(encode(&paste(MAX_LINE - overhead)).unwrap().len(), MAX_LINE);
        assert_eq!(encode(&paste(MAX_LINE - overhead + 1)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(decode::<Request>(&vec![b' '; MAX_LINE + 1]).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
