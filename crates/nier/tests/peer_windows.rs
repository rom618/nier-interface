#![cfg(windows)]
mod common;

use nier::platform::proc::start_time;
use nier::platform::term::client;
use nier::platform::term_wire::{Request, Response};
use nier::services::peer::{Peer, PeerJudge, ProcPeer, Verdict};
use nier::services::procs::{ProcFs, ProcessLister};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::os::windows::io::AsRawSocket;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::net::{TcpListener, TcpSocket};
use tokio::runtime::Runtime;
use windows_sys::Win32::Networking::WinSock::{IPPROTO_IPV6, IPV6_V6ONLY, setsockopt};
use windows_sys::Win32::System::Threading::DETACHED_PROCESS;

const PATIENCE: Duration = Duration::from_secs(60);
const AGENT: &str = "agent's process";
const UNKNOWN: &str = "could not tell which process";

/// `NIER_TERM_HOST` belongs to the whole test process: one test at a time.
static ONE_HOST: Mutex<()> = Mutex::new(());

fn until<T>(what: &str, mut probe: impl FnMut() -> Result<T, String>) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match probe() {
            Ok(found) => return found,
            Err(last) if Instant::now() > deadline => panic!("never {what}; last seen:\n{last}"),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// An IPv6 socket that also speaks IPv4, through mapped addresses.
fn both_families() -> io::Result<TcpSocket> {
    let socket = TcpSocket::new_v6()?;
    let off = 0i32;
    // SAFETY: the socket is open and the value is the 4 bytes this option takes.
    let failed = unsafe { setsockopt(socket.as_raw_socket() as usize, IPPROTO_IPV6, IPV6_V6ONLY, (&raw const off).cast(), 4) };
    if failed != 0 { Err(io::Error::last_os_error()) } else { Ok(socket) }
}

/// The status and body of the request that carries the client key. An IPv4-mapped address is reached from an IPv6 socket.
async fn get(to: SocketAddr) -> (u16, String) {
    let socket = match to {
        SocketAddr::V4(_) => TcpSocket::new_v4(),
        SocketAddr::V6(a) if a.ip().to_ipv4_mapped().is_some() => both_families(),
        SocketAddr::V6(_) => TcpSocket::new_v6(),
    };
    let mut stream = socket.unwrap().connect(to).await.unwrap_or_else(|e| panic!("cannot reach {to}: {e}"));
    let request = format!("GET /api/topics HTTP/1.1\r\nhost: nier\r\nx-nier-client: {}\r\nconnection: close\r\n\r\n", common::CLIENT_TOKEN);
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).await.unwrap();
    (out.split_whitespace().nth(1).unwrap().parse().unwrap(), out)
}

struct Host {
    child: Child,
    dir: tempfile::TempDir,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Rig {
    host: Option<Host>,
    env: common::Env,
    rt: Runtime,
    suffix: String,
    _one: MutexGuard<'static, ()>,
}

impl Rig {
    /// The server of the crate, its terminal host name set, no host running yet.
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let one = ONE_HOST.lock().unwrap_or_else(PoisonError::into_inner);
        let suffix = format!("peer-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        // SAFETY: on Windows the environment may be written while other threads read it.
        unsafe { std::env::set_var("NIER_TERM_HOST", &suffix) };
        let rt = Runtime::new().unwrap();
        let env = rt.block_on(common::env());
        Self { host: None, env, rt, suffix, _one: one }
    }

    /// A real host with the bundled console, as the server of this test will ask it.
    fn start_host(&mut self) {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("nier.exe");
        std::fs::copy(env!("CARGO_BIN_EXE_nier"), &program).unwrap();
        let pair = std::env::var_os("NIER_TEST_CONPTY").expect("NIER_TEST_CONPTY: the folder .github/ci/conpty.ps1 filled");
        for name in ["conpty.dll", "OpenConsole.exe"] {
            std::fs::copy(Path::new(&pair).join(name), dir.path().join(name)).unwrap();
        }
        let child = Command::new(program).arg("term-host").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        self.host = Some(Host { child, dir });
        until("listening", || client::call_at(&self.suffix, &Request::Info).map_err(|e| e.to_string()));
    }

    fn serve_on(&self, listener: TcpListener) -> SocketAddr {
        let addr = listener.local_addr().unwrap();
        let router = nier::router(self.env.state.clone());
        self.rt.spawn(async move { axum::serve(listener, router.into_make_service_with_connect_info::<Peer>()).await });
        addr
    }

    fn serve(&self, address: &str) -> SocketAddr {
        self.serve_on(self.rt.block_on(TcpListener::bind(address)).unwrap())
    }

    /// Listens on `[::]` for both families.
    fn serve_both(&self) -> u16 {
        let _inside = self.rt.enter();
        let socket = both_families().unwrap();
        socket.bind("[::]:0".parse().unwrap()).unwrap();
        self.serve_on(socket.listen(64).unwrap()).port()
    }

    fn get(&self, to: SocketAddr) -> (u16, String) {
        self.rt.block_on(get(to))
    }

    fn accepted(&self, to: SocketAddr) {
        let (status, body) = self.get(to);
        assert_eq!(status, 200, "{to}: {body}");
    }

    fn refused(&self, to: SocketAddr, why: &str) {
        let (status, body) = self.get(to);
        assert!(status == 403 && body.contains(why), "{to}: {body}");
    }

    fn open(&self, name: &str, argv: Vec<String>, env: &[(&str, String)]) {
        let cwd = self.host.as_ref().unwrap().dir.path().to_string_lossy().into_owned();
        let env = env.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        let request = Request::NewSession { name: name.into(), cwd, cols: 200, rows: 50, env, argv };
        let response = client::call_at(&self.suffix, &request).unwrap();
        assert!(response.ok, "{response:?}");
    }

    fn screen(&self, name: &str) -> String {
        let response = client::call_at(&self.suffix, &Request::Capture { name: name.into(), history: 200 }).unwrap();
        response.text.clone().unwrap_or_else(|| format!("{response:?}"))
    }

    /// Runs curl.exe at a prompt inside a session and returns the status and body it got.
    fn curl_in_session(&self, name: &str, url: &str) -> (String, String) {
        self.open(name, vec!["cmd.exe".into(), "/d".into(), "/q".into()], &[]);
        until("at its prompt", || Some(self.screen(name)).filter(|s| s.contains('>')).ok_or_else(|| self.screen(name)));
        let body = self.host.as_ref().unwrap().dir.path().join(format!("{name}.body"));
        let line = format!("%SystemRoot%\\System32\\curl.exe -s -g -m 30 -o \"{}\" -w \"CODE %{{http_code}}\\n\" -H \"x-nier-client: {}\" {url}\r", body.display(), common::CLIENT_TOKEN);
        let typed = client::call_at(&self.suffix, &Request::Input { name: name.into(), hex: hex::encode(line) }).unwrap();
        assert!(typed.ok, "{typed:?}");
        let status = until("answered", || {
            let screen = self.screen(name);
            screen.lines().find_map(|l| l.strip_prefix("CODE ")).map(String::from).ok_or(screen)
        });
        (status, std::fs::read_to_string(body).unwrap_or_default())
    }

    fn refused_in_session(&self, name: &str, url: &str) {
        let (status, body) = self.curl_in_session(name, url);
        assert!(status == "403" && body.contains(AGENT), "{url}: {status} {body}");
    }
}

#[test]
fn the_test_process_passes_and_curl_inside_a_session_gets_403() {
    let mut rig = Rig::new();
    let addr = rig.serve("127.0.0.1:0");
    rig.start_host();
    rig.accepted(addr);
    rig.refused_in_session("s", &format!("http://{addr}/api/topics"));
    rig.accepted(addr);
}

#[test]
fn a_detached_grandchild_of_a_session_gets_403() {
    let mut rig = Rig::new();
    let addr = rig.serve("127.0.0.1:0");
    rig.start_host();
    let out = rig.host.as_ref().unwrap().dir.path().join("answer");
    let env = [("NIER_HELPER", "parent".to_string()), ("NIER_HELPER_URL", format!("http://{addr}/api/topics")), ("NIER_HELPER_OUT", out.to_string_lossy().into_owned())];
    rig.open("s", program_argv(), &env);
    let answer = until("answered", || std::fs::read_to_string(&out).map_err(|e| format!("{e}\n{}", rig.screen("s"))));
    assert!(answer.contains(AGENT) && answer.ends_with("CODE 403"), "{answer}");
}

#[test]
fn ipv6_loopback_is_told_apart_the_same_way() {
    let mut rig = Rig::new();
    let addr = rig.serve("[::1]:0");
    rig.start_host();
    rig.accepted(addr);
    rig.refused_in_session("s", &format!("http://{addr}/api/topics"));
}

#[test]
fn listeners_on_every_address_and_mapped_clients_are_told_apart() {
    let mut rig = Rig::new();
    let both = rig.serve_both();
    let v4 = rig.serve("0.0.0.0:0").port();
    rig.start_host();
    let at = |address: &str| address.parse::<SocketAddr>().unwrap();
    // The server sees a mapped peer whose socket is in the IPv4 table.
    rig.accepted(at(&format!("127.0.0.1:{both}")));
    rig.refused_in_session("dual", &format!("http://127.0.0.1:{both}/api/topics"));
    rig.accepted(at(&format!("[::1]:{both}")));
    rig.accepted(at(&format!("127.0.0.1:{v4}")));
    rig.refused_in_session("any", &format!("http://127.0.0.1:{v4}/api/topics"));
    // The server sees an IPv4 peer whose socket is in the IPv6 table.
    let mapped = format!("[::ffff:127.0.0.1]:{v4}");
    rig.accepted(at(&mapped));
    rig.open("mapped", program_argv(), &[("NIER_HELPER", "fetch".to_string()), ("NIER_HELPER_URL", mapped)]);
    let screen = until("answered", || Some(rig.screen("mapped")).filter(|s| s.contains("DONE")).ok_or_else(|| rig.screen("mapped")));
    assert!(screen.contains("CODE 403") && screen.contains("AGENT yes"), "{screen}");
}

#[test]
fn without_a_host_nobody_is_an_agent_and_no_session_is_listed() {
    let rig = Rig::new();
    let addr = rig.serve("127.0.0.1:0");
    rig.accepted(addr);
    assert_eq!(ProcFs.tmux_sessions(), Vec::<String>::new());
}

#[test]
fn the_open_sessions_are_listed() {
    let mut rig = Rig::new();
    rig.start_host();
    assert_eq!(ProcFs.tmux_sessions(), Vec::<String>::new());
    for name in ["nier-1", "nier-2"] {
        rig.open(name, vec!["cmd.exe".into()], &[]);
    }
    assert_eq!(ProcFs.tmux_sessions(), ["nier-1", "nier-2"]);
}

/// Answers every request with `reply`; `None` accepts and never reads nor answers.
fn fake_host(rig: &Rig, reply: Arc<Mutex<Option<String>>>) {
    async fn answer(pipe: NamedPipeServer, reply: String) {
        let mut pipe = BufReader::new(pipe);
        let mut line = String::new();
        pipe.read_line(&mut line).await.unwrap();
        if !reply.is_empty() {
            pipe.write_all(reply.as_bytes()).await.unwrap();
            // The client closes once it has read; closing first would discard the answer.
            let _ = pipe.read_to_end(&mut Vec::new()).await;
        }
    }
    let name = client::pipe_name(&rig.suffix);
    let _inside = rig.rt.enter();
    let mut next = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
    rig.rt.spawn(async move {
        let mut silent = Vec::new();
        loop {
            next.connect().await.unwrap();
            let pipe = std::mem::replace(&mut next, ServerOptions::new().create(&name).unwrap());
            let reply = reply.lock().unwrap().clone();
            match reply {
                Some(reply) => drop(tokio::spawn(answer(pipe, reply))),
                None => silent.push(pipe),
            }
        }
    });
}

#[test]
fn a_host_that_answers_nonsense_is_not_believed() {
    let rig = Rig::new();
    let reply = Arc::new(Mutex::new(Some(String::new())));
    fake_host(&rig, reply.clone());
    let addr = rig.serve("127.0.0.1:0");
    let answers = ["garbage\n", "", "{\"ok\":true}\n", "{\"ok\":false,\"code\":\"denied\",\"error\":\"cannot open\"}\n", "{\"session\":null}\n"];
    for answer in answers {
        *reply.lock().unwrap() = Some(answer.into());
        rig.refused(addr, UNKNOWN);
    }
    // The control: this fake is believed when it speaks properly.
    *reply.lock().unwrap() = Some("{\"ok\":true,\"session\":null}\n".into());
    rig.accepted(addr);
    *reply.lock().unwrap() = Some("{\"ok\":true,\"session\":\"s\",\"comm\":\"prog\"}\n".into());
    rig.refused(addr, AGENT);
}

#[test]
fn a_host_that_never_answers_is_given_up_on() {
    let rig = Rig::new();
    fake_host(&rig, Arc::new(Mutex::new(None)));
    let addr = rig.serve("127.0.0.1:0");
    let begun = Instant::now();
    rig.refused(addr, UNKNOWN);
    let taken = begun.elapsed();
    assert!(taken >= Duration::from_secs(4) && taken < Duration::from_secs(20), "{taken:?}");
    // A request larger than the pipe holds: the write is bounded too.
    let paste = Request::Paste { name: "s".into(), text: "x".repeat(1 << 20) };
    for request in [Request::Info, paste] {
        let begun = Instant::now();
        let failed = client::call_within(&rig.suffix, &request, Duration::from_secs(2)).unwrap_err();
        assert_eq!(failed.kind(), io::ErrorKind::TimedOut, "{failed}");
        assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
    }
    let begun = Instant::now();
    assert_eq!(client::call(&Request::Info).map(|r: Response| r.ok).unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!(begun.elapsed() >= Duration::from_secs(29) && begun.elapsed() < Duration::from_secs(45), "{:?}", begun.elapsed());
}

#[test]
fn a_connection_absent_from_the_tables_follows_the_linux_rule() {
    let at = |address: &str| address.parse::<SocketAddr>().unwrap();
    for loopback in ["127.0.0.1:1", "[::1]:1", "[::ffff:127.0.0.1]:1"] {
        assert!(matches!(ProcPeer.judge(at(loopback), at("127.0.0.1:2")), Verdict::Unknown(_)), "{loopback}");
    }
    assert_eq!(ProcPeer.judge(at("192.0.2.9:40000"), at("192.0.2.1:7340")), Verdict::Remote);
}

/// The command line of this test binary acting as the program of a session.
fn program_argv() -> Vec<String> {
    let me = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    [me.as_str(), "child_process_entry", "--exact", "--nocapture", "--test-threads=1", "-q"].map(String::from).to_vec()
}

fn detached(mode: &str) -> Command {
    let me = program_argv();
    let mut command = Command::new(&me[0]);
    command.args(&me[1..]).env("NIER_HELPER", mode).creation_flags(DETACHED_PROCESS).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    out.write_all(format!("{line}\r\n").as_bytes()).and_then(|()| out.flush()).unwrap();
}

/// Waits until its parent is gone, so that nothing links it to the session but the job.
fn orphan_request() {
    let parent: u32 = std::env::var("NIER_HELPER_PARENT").unwrap().parse().unwrap();
    until("orphaned", || if start_time(parent).is_none() { Ok(()) } else { Err(format!("{parent} still runs")) });
    let out = PathBuf::from(std::env::var_os("NIER_HELPER_OUT").unwrap());
    let curl = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32").join("curl.exe");
    let header = format!("x-nier-client: {}", common::CLIENT_TOKEN);
    let url = std::env::var("NIER_HELPER_URL").unwrap();
    let made = Command::new(curl).args(["-s", "-m", "30", "-w", "CODE %{http_code}", "-H", &header, &url]).output().unwrap();
    let part = out.with_extension("part");
    std::fs::write(&part, made.stdout).unwrap();
    std::fs::rename(part, out).unwrap();
}

/// Not a test of its own: the program the sessions above run. Without `NIER_HELPER` it does nothing.
#[test]
fn child_process_entry() {
    let Ok(mode) = std::env::var("NIER_HELPER") else { return };
    say("");
    match mode.as_str() {
        "parent" => {
            let mut middle = detached("middle").spawn().unwrap();
            middle.wait().unwrap();
        }
        "middle" => drop(detached("grandchild").env("NIER_HELPER_PARENT", std::process::id().to_string()).spawn().unwrap()),
        "grandchild" => orphan_request(),
        "fetch" => {
            let to = std::env::var("NIER_HELPER_URL").unwrap().parse().unwrap();
            let (status, body) = Runtime::new().unwrap().block_on(get(to));
            say(&format!("CODE {status}"));
            say(&format!("AGENT {}", if body.contains(AGENT) { "yes" } else { "no" }));
        }
        _ => {}
    }
    if matches!(mode.as_str(), "parent" | "fetch") {
        say("DONE");
        std::thread::sleep(Duration::from_secs(600));
    }
}
