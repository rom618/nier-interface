#![cfg(windows)]

use nier::engine::InputBox;
use nier::engine::claude_code::pane;
use nier::engine::claude_code::termhost::{parse::key_bytes, pipe::PipeLink, runner::HostRunner};
use nier::engine::claude_code::tmux::{self, TmuxRunner};
use nier::platform::proc::start_time;
use nier::platform::term::client;
use nier::platform::term_wire::{Console, ErrorCode, Request, Response};
use std::io::{BufRead, BufReader, Read, Write};
use std::mem::{size_of, zeroed};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Console::{ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Threading::{DETACHED_PROCESS, GetProcessHandleCount, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

const NIER: &str = env!("CARGO_BIN_EXE_nier");
/// Set in the environment of every test host, as the secrets of `nier.env` are in the server's.
const SECRET: &str = "NIER_TEST_SERVER_SECRET";
const PATIENCE: Duration = Duration::from_secs(30);

fn unique() -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    format!("test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))
}

/// A folder holding the program under test and, for the bundled console, the pair `.github/ci/conpty.ps1` fetched.
fn install(console: Console) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("nier.exe");
    std::fs::copy(NIER, &program).unwrap();
    if console == Console::Bundled {
        let pair = std::env::var_os("NIER_TEST_CONPTY").expect("NIER_TEST_CONPTY: the folder .github/ci/conpty.ps1 filled");
        for name in ["conpty.dll", "OpenConsole.exe"] {
            std::fs::copy(Path::new(&pair).join(name), dir.path().join(name)).unwrap();
        }
    }
    (dir, program)
}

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

fn has_line(screen: &str, line: &str) -> bool {
    screen.lines().any(|l| l == line)
}

/// The command line of this test binary acting as the program of a session.
fn program_argv() -> Vec<String> {
    let me = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    [me.as_str(), "child_process_entry", "--exact", "--nocapture", "--test-threads=1", "-q"].map(String::from).to_vec()
}

fn cmd() -> Vec<String> {
    vec!["cmd.exe".into(), "/d".into(), "/q".into()]
}

struct Host {
    child: Child,
    id: String,
    dir: TempDir,
}

impl Host {
    fn new(console: Console) -> Self {
        let (dir, program) = install(console);
        let id = unique();
        let child = Command::new(program).arg("term-host").env("NIER_TERM_HOST", &id).env(SECRET, "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let host = Self { child, id, dir };
        until("listening", || client::call_at(&host.id, &Request::Info).map_err(|e| e.to_string()));
        host
    }

    fn call(&self, request: Request) -> Response {
        client::call_at(&self.id, &request).unwrap()
    }

    fn ok(&self, request: Request) -> Response {
        let response = self.call(request.clone());
        assert!(response.ok, "{request:?} -> {response:?}");
        response
    }

    fn request(&self, name: &str, argv: Vec<String>, env: &[(&str, &str)]) -> Request {
        let env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Request::NewSession { name: name.into(), cwd: self.dir.path().to_string_lossy().into_owned(), cols: 200, rows: 50, env, argv }
    }

    fn open(&self, name: &str, argv: Vec<String>, env: &[(&str, &str)]) -> u32 {
        self.ok(self.request(name, argv, env)).pid.unwrap()
    }

    /// A session running this test binary in the given mode.
    fn program(&self, name: &str, mode: &str) -> u32 {
        self.open(name, program_argv(), &[("NIER_HELPER", mode), ("NIER_HELPER_HOST", &self.id)])
    }

    fn capture(&self, name: &str, history: u32) -> String {
        self.ok(Request::Capture { name: name.into(), history }).text.unwrap()
    }

    fn wait_screen(&self, name: &str, what: &str, seen: impl Fn(&str) -> bool) -> String {
        until(what, || {
            let response = self.call(Request::Capture { name: name.into(), history: 0 });
            let screen = response.text.clone().unwrap_or_else(|| format!("{response:?}"));
            if seen(&screen) { Ok(screen) } else { Err(screen) }
        })
    }

    fn keys(&self, name: &str, bytes: &[u8]) {
        self.ok(Request::Input { name: name.into(), hex: hex::encode(bytes) });
    }

    fn shell(&self, name: &str) -> u32 {
        let pid = self.open(name, cmd(), &[]);
        self.wait_screen(name, "at its prompt", |s| s.contains('>'));
        pid
    }

    fn alive(&self, name: &str) -> bool {
        self.ok(Request::HasSession { name: name.into() }).alive.unwrap()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Every process of the machine, as (pid, parent, program).
fn processes() -> Vec<(u32, u32, String)> {
    let mut all = Vec::new();
    // SAFETY: the snapshot handle is checked by the first call, and the entry carries its size.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            all.push((entry.th32ProcessID, entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..len])));
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    all
}

fn handle_count(pid: u32) -> u32 {
    let mut count = 0;
    // SAFETY: a failed open makes the count call fail, which is checked.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        assert_ne!(GetProcessHandleCount(process, &mut count), 0);
        CloseHandle(process);
    }
    count
}

#[test]
fn a_shell_echoes_on_both_consoles() {
    for console in [Console::Bundled, Console::System] {
        let host = Host::new(console);
        assert_eq!(host.ok(Request::Info).console, Some(console));
        host.shell("s");
        host.keys("s", b"echo hello-from-the-host\r");
        host.wait_screen("s", "echoed", |s| has_line(s, "hello-from-the-host"));
        // The library falls back to the console of Windows without saying so: see which one really runs.
        let bundled = processes().iter().any(|(_, parent, name)| *parent == host.child.id() && name.eq_ignore_ascii_case("OpenConsole.exe"));
        assert_eq!(bundled, console == Console::Bundled, "{console:?}");
        let screen = host.capture("s", 0);
        assert_eq!(screen.lines().count(), 50, "one line per row:\n{screen}");
        assert!(screen.lines().all(|l| !l.ends_with(' ')), "right-trimmed:\n{screen}");
    }
}

#[test]
fn accents_and_the_box_characters_go_in_and_come_out() {
    let host = Host::new(Console::Bundled);
    host.shell("s");
    host.keys("s", "echo é à ç ❯ ─\r".as_bytes());
    host.wait_screen("s", "echoed", |s| has_line(s, "é à ç ❯ ─"));
}

#[test]
fn rows_stay_apart_and_the_history_is_captured_on_both_consoles() {
    for console in [Console::Bundled, Console::System] {
        let host = Host::new(console);
        host.program("s", "lines");
        let screen = host.wait_screen("s", "done", |s| has_line(s, "DONE"));
        let lines: Vec<&str> = screen.lines().collect();
        let wide = lines.iter().position(|l| l.starts_with("aaa")).unwrap_or_else(|| panic!("{console:?}:\n{screen}"));
        assert_eq!(lines[wide], "a".repeat(200), "{console:?}");
        assert_eq!(lines[wide + 1], "b".repeat(50), "{console:?}");
        assert!(!has_line(&screen, "line 001"), "{console:?}:\n{screen}");
        let all = host.capture("s", 500);
        let numbered: Vec<&str> = all.lines().filter(|l| l.starts_with("line ")).collect();
        let expected: Vec<String> = (1..=120).map(|n| format!("line {n:03}")).collect();
        assert_eq!(numbered, expected, "{console:?}");
        assert_eq!(host.capture("s", 10).lines().count(), 60, "{console:?}");
    }
}

#[test]
fn a_paste_of_three_lines_runs_three_commands() {
    let host = Host::new(Console::Bundled);
    host.shell("s");
    host.ok(Request::Paste { name: "s".into(), text: "echo first\necho second\necho third\n".into() });
    let screen = host.wait_screen("s", "ran all three", |s| has_line(s, "third"));
    assert!(has_line(&screen, "first") && has_line(&screen, "second"), "{screen}");
}

/// What the program read, chunk by chunk.
fn chunks(screen: &str) -> Vec<String> {
    screen.lines().filter_map(|l| l.strip_prefix("got ")).map(String::from).collect()
}

#[test]
fn keys_and_pastes_reach_a_raw_program_as_typed() {
    let host = Host::new(Console::Bundled);
    let text = "a\nb é\nc";
    for (name, mode, brackets) in [("plain", "raw", false), ("bracketed", "raw-brackets", true)] {
        host.program(name, mode);
        host.wait_screen(name, "reading", |s| has_line(s, "READY"));
        host.ok(Request::Paste { name: name.into(), text: text.into() });
        let body = hex::encode("a\rb é\rc");
        let expected = if brackets { format!("1b5b3230307e{body}1b5b3230317e") } else { body };
        host.wait_screen(name, &format!("given {expected}"), |s| chunks(s).concat() == expected);
    }
    let before = chunks(&host.capture("plain", 0)).len();
    for key in ["Enter", "Escape", "3", "C-u", "C-b", "C-j"] {
        host.keys("plain", key_bytes(key).unwrap());
    }
    let expected = ["0d", "1b", "33", "15", "02", "0a"].concat();
    host.wait_screen("plain", "given every key", |s| chunks(s)[before..].concat() == expected);
}

#[test]
fn escape_followed_at_once_by_a_key_is_not_read_as_alt() {
    let host = Host::new(Console::Bundled);
    host.program("s", "keys");
    host.wait_screen("s", "reading", |s| has_line(s, "READY"));
    for _ in 0..20 {
        host.keys("s", key_bytes("Escape").unwrap());
        host.keys("s", b"x");
    }
    // Virtual key and Alt bits of every key press: an Escape joined to the next key would be one press of x with Alt.
    let expected = ["key 1b 0", "key 58 0"].repeat(20);
    let pressed = |s: &str| s.lines().filter(|l| l.starts_with("key ")).map(String::from).collect::<Vec<_>>();
    let screen = host.wait_screen("s", "given 40 keys", |s| pressed(s).len() >= expected.len());
    assert_eq!(pressed(&screen), expected, "{screen}");
}

#[test]
fn the_captured_screen_is_understood_by_the_pane_reader() {
    let host = Host::new(Console::Bundled);
    host.program("s", "box");
    let next = || host.keys("s", b"n");
    let idle = host.wait_screen("s", "idle", |s| has_line(s, "STATE idle"));
    assert!(has_line(&idle, &"─".repeat(200)), "{idle}");
    assert!(has_line(&idle, &format!("{} répétition ─", "─".repeat(187))), "{idle}");
    assert!(pane::input_box_shown(&idle), "{idle}");
    assert_eq!(pane::read_input_box(&idle), InputBox::Text("héllo à l'élève ❯ déjà".into()), "{idle}");
    assert!(!pane::activity_around_box(&idle), "{idle}");
    next();
    let busy = host.wait_screen("s", "busy", |s| has_line(s, "STATE busy"));
    assert!(pane::activity_around_box(&busy), "{busy}");
    assert_eq!(pane::read_input_box(&busy), InputBox::Busy, "{busy}");
    assert!(!busy.contains("héllo"), "the redraw replaced the box:\n{busy}");
    next();
    let full = host.wait_screen("s", "on the alternate screen", |s| has_line(s, "STATE alternate"));
    assert_eq!(pane::input_box_text(&full), Some("première ligne\nseconde ligne".into()), "{full}");
    assert!(!full.contains("earlier answer"), "{full}");
    next();
    let back = host.wait_screen("s", "back", |s| has_line(s, "STATE busy") && !s.contains("première"));
    assert_eq!(pane::read_input_box(&back), InputBox::Busy, "{back}");
}

#[test]
fn a_session_gets_the_users_environment_and_nothing_of_the_server() {
    let host = Host::new(Console::Bundled);
    host.open("s", program_argv(), &[("NIER_HELPER", "env"), ("NIER_EXTRA", "extra é=1;2"), ("path_probe", "lower"), ("PATH_PROBE", "upper")]);
    let screen = host.wait_screen("s", "done", |s| has_line(s, "DONE"));
    for line in ["secret=absent", "host=absent", "profile=present", "path=present", "extra=extra é=1;2", "probe=upper"] {
        assert!(has_line(&screen, line), "{line} missing:\n{screen}");
    }
}

#[test]
fn arguments_arrive_as_they_were_given() {
    let host = Host::new(Console::Bundled);
    let given = ["", "a b", "q\"uote", "back\\slash\\", "end quote \\\"", "é ❯ ;&|<>^%", "two\nlines", "--tools"];
    let mut argv = program_argv();
    argv.push("--".into());
    argv.extend(given.map(String::from));
    host.open("s", argv, &[("NIER_HELPER", "args")]);
    let screen = host.wait_screen("s", "done", |s| has_line(s, "DONE"));
    let seen: Vec<&str> = screen.lines().filter_map(|l| l.strip_prefix("arg =")).collect();
    assert_eq!(seen, given.map(hex::encode), "{screen}");
}

/// The number printed after `label` on its own line.
fn printed(screen: &str, label: &str) -> u32 {
    screen.lines().find_map(|l| l.strip_prefix(label)?.trim().parse().ok()).unwrap_or_else(|| panic!("no {label} in:\n{screen}"))
}

#[test]
fn every_descendant_is_owned_and_a_kill_leaves_none() {
    let host = Host::new(Console::Bundled);
    let root = host.program("tree-1", "tree");
    let screen = host.wait_screen("tree-1", "grown", |s| s.lines().any(|l| l.starts_with("leaf ")) && s.lines().any(|l| l.starts_with("detached ")));
    let pids = [root, printed(&screen, "middle "), printed(&screen, "leaf "), printed(&screen, "detached ")];
    let program = std::env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().into_owned();
    for (pid, comm) in pids.into_iter().zip([program.as_str(), "cmd", &program, &program]) {
        let owner = host.ok(Request::Owns { pid });
        assert_eq!((owner.session, owner.comm.as_deref()), (Some(Some("tree-1".into())), Some(comm)), "pid {pid}");
    }
    for outside in [std::process::id(), host.child.id()] {
        assert_eq!(host.ok(Request::Owns { pid: outside }).session, Some(None));
    }
    let gone = host.call(Request::Owns { pid: 0xFFFF_FFF0 });
    assert_eq!((gone.ok, gone.session), (false, None), "an unknown process is never called free");
    assert!(pids.iter().all(|p| start_time(*p).is_some()));
    host.ok(Request::KillSession { name: "tree-1".into() });
    assert!(!host.alive("tree-1"));
    assert_eq!(pids.map(start_time), [None; 4], "left running after the kill: {pids:?}");
}

#[test]
fn a_session_ends_with_its_first_process_and_takes_the_others() {
    let host = Host::new(Console::Bundled);
    host.program("s", "orphan");
    let screen = host.wait_screen("s", "started", |s| s.lines().any(|l| l.starts_with("detached ")));
    let left = printed(&screen, "detached ");
    assert!(start_time(left).is_some());
    host.keys("s", b"x");
    until("gone", || if host.alive("s") { Err("the session is still listed".into()) } else { Ok(()) });
    until("ended with it", || if start_time(left).is_none() { Ok(()) } else { Err(format!("process {left} still runs")) });
}

#[test]
fn a_client_inside_a_session_is_denied() {
    let host = Host::new(Console::Bundled);
    host.shell("victim");
    host.program("s", "call");
    let screen = host.wait_screen("s", "answered", |s| has_line(s, "DONE"));
    let replies: Vec<&str> = screen.lines().filter(|l| l.starts_with("reply ")).collect();
    assert_eq!(replies, ["reply info denied", "reply input denied", "reply capture denied", "reply shutdown denied", "reply owns denied"], "{screen}");
    assert!(!host.capture("victim", 0).contains("typed-by-another"));
    // The session still holds its silent connections: the host must answer all the same.
    assert!(has_line(&screen, "holding 16"), "{screen}");
    host.ok(Request::Info);
}

#[tokio::test]
async fn nobody_else_can_serve_the_name_of_a_running_host() {
    let host = Host::new(Console::Bundled);
    let name = client::pipe_name(&host.id);
    for _ in 0..3 {
        let squat = tokio::net::windows::named_pipe::ServerOptions::new().max_instances(254).create(&name);
        assert!(squat.is_err(), "another instance of {name} was created");
        host.ok(Request::Info);
    }
    let mut second = Command::new(host.dir.path().join("nier.exe")).arg("term-host").env("NIER_TERM_HOST", &host.id).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let status = until("gone", || second.try_wait().unwrap().ok_or_else(|| "the second host still runs".to_string()));
    assert!(status.success(), "{status}");
    host.ok(Request::Info);
}

#[test]
fn errors_carry_their_code_and_shutdown_waits_for_the_sessions() {
    let mut host = Host::new(Console::Bundled);
    let info = host.ok(Request::Info);
    assert_eq!((info.proto, info.sessions), (Some(1), Some(0)));
    let code = |request| host.call(request).code;
    let gone = || "none".to_string();
    assert_eq!(code(Request::Capture { name: gone(), history: 0 }), Some(ErrorCode::NoSession));
    assert_eq!(code(Request::Input { name: gone(), hex: "41".into() }), Some(ErrorCode::NoSession));
    assert_eq!(code(Request::Paste { name: gone(), text: "a".into() }), Some(ErrorCode::NoSession));
    assert_eq!(code(Request::KillSession { name: gone() }), Some(ErrorCode::NoSession));
    assert!(!host.alive("none"));
    host.shell("one");
    assert_eq!(code(host.request("one", cmd(), &[])), Some(ErrorCode::Exists));
    assert_eq!(code(Request::Input { name: "one".into(), hex: "zz".into() }), Some(ErrorCode::BadRequest));
    let missing = host.call(host.request("two", vec![r"C:\no\such\program.exe".into()], &[]));
    assert_eq!(missing.code, Some(ErrorCode::Spawn), "{missing:?}");
    let long = host.call(host.request("two", vec!["cmd.exe".into(), "x".repeat(33_000)], &[]));
    assert_eq!(long.code, Some(ErrorCode::Spawn));
    assert!(long.error.unwrap().contains("33009 characters"));
    assert_eq!(host.ok(Request::ListSessions).names, Some(vec!["one".to_string()]));
    assert_eq!(code(Request::Shutdown), Some(ErrorCode::NotEmpty));
    host.ok(Request::KillSession { name: "one".into() });
    host.ok(Request::Shutdown);
    let status = until("stopped", || host.child.try_wait().unwrap().ok_or_else(|| "the host still runs".to_string()));
    assert!(status.success(), "{status}");
    assert_eq!(client::call_at(&host.id, &Request::Info).unwrap_err().kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn twenty_sessions_leave_no_handle_behind() {
    let host = Host::new(Console::Bundled);
    let round = |n: usize| {
        let name = format!("s{n}");
        host.shell(&name);
        // Both ways out: killed, and ending by itself.
        if n % 2 == 0 {
            host.ok(Request::KillSession { name });
        } else {
            host.keys(&name, b"exit\r");
            until("gone", || if host.alive(&name) { Err(name.clone()) } else { Ok(()) });
        }
    };
    (0..4).for_each(&round);
    std::thread::sleep(Duration::from_secs(3));
    let before = handle_count(host.child.id());
    (4..24).for_each(&round);
    let mut after = 0;
    until("back to the handles it had", || {
        after = handle_count(host.child.id());
        if after <= before + 10 { Ok(()) } else { Err(format!("{before} handles before 20 sessions, {after} after")) }
    });
    // Written past the capture of the test runner, so that the CI log keeps the figures.
    writeln!(std::io::stderr(), "host handles: {before} before 20 sessions, {after} after").unwrap();
}

#[test]
fn the_host_outlives_the_one_that_started_it() {
    let (dir, program) = install(Console::Bundled);
    let id = unique();
    let me = program_argv();
    let mut starter = Command::new(&me[0]).args(&me[1..]).env("NIER_HELPER", "starter").env("NIER_HELPER_HOST", &id).env("NIER_HELPER_PROGRAM", &program).env(SECRET, "1").stdin(Stdio::null()).stdout(Stdio::piped()).spawn().unwrap();
    let mut output = BufReader::new(starter.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("STARTED") {
        line.clear();
        assert_ne!(output.read_line(&mut line).unwrap(), 0, "the starter ended early");
    }
    starter.kill().unwrap();
    starter.wait().unwrap();
    // The end of the starter's output is only reached if the host holds none of its handles.
    let (closed, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || closed.send(output.read_to_end(&mut Vec::new()).is_ok()));
    assert_eq!(end.recv_timeout(Duration::from_secs(10)), Ok(true), "the host inherited a handle of its starter");
    let call = |request| client::call_at(&id, &request).unwrap();
    let info = call(Request::Info);
    assert_eq!((info.sessions, info.console), (Some(1), Some(Console::Bundled)), "{info:?}");
    // Ctrl+C still interrupts, although the host was started in its own process group.
    let typed = |bytes: &[u8]| assert!(call(Request::Input { name: "kept".into(), hex: hex::encode(bytes) }).ok);
    let wait = |what: &str, seen: &dyn Fn(&str) -> bool| {
        until(what, || {
            let screen = call(Request::Capture { name: "kept".into(), history: 0 }).text.unwrap_or_default();
            if seen(&screen) { Ok(()) } else { Err(screen) }
        })
    };
    wait("at its prompt", &|s| s.contains('>'));
    typed(b"ping -n 600 127.0.0.1\r");
    wait("pinging", &|s| s.contains("127.0.0.1:"));
    typed(b"\x03");
    typed(b"echo after-the-interrupt\r");
    wait("interrupted", &|s| has_line(s, "after-the-interrupt"));
    assert!(call(Request::KillSession { name: "kept".into() }).ok);
    assert!(call(Request::Shutdown).ok);
    drop(dir);
}

#[test]
fn a_host_of_another_build_is_replaced_only_when_empty() {
    let mut host = Host::new(Console::Bundled);
    let build = host.ok(Request::Info).build.unwrap();
    client::retire_other_build(&host.id, &build).unwrap();
    host.shell("s");
    client::retire_other_build(&host.id, "another-build").unwrap();
    assert!(host.alive("s"));
    host.ok(Request::KillSession { name: "s".into() });
    client::retire_other_build(&host.id, "another-build").unwrap();
    assert_eq!(client::call_at(&host.id, &Request::Info).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    until("stopped", || host.child.try_wait().unwrap().ok_or_else(|| "the host still runs".to_string()));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tmux_calls_of_the_engine_drive_a_host_they_start() {
    let (dir, program) = install(Console::Bundled);
    let id = unique();
    let runner = HostRunner::new(PipeLink::at(&id, &program));
    let run = async |args: Vec<String>| runner.run(args, None).await.unwrap();
    assert!(!run(tmux::has_session("nier-1")).await.success);
    let cwd = dir.path().to_string_lossy().into_owned();
    let env = [("NIER_EXTRA".to_string(), "from the engine".to_string())];
    assert!(run(tmux::new_session("nier-1", &cwd, &env, &cmd())).await.success);
    assert!(run(tmux::has_session("nier-1")).await.success);
    assert_eq!(run(tmux::list_sessions()).await.stdout, "nier-1\n");
    let shown = async |line: &str| {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let screen = run(tmux::capture_history("nier-1", 500)).await.stdout;
            if has_line(&screen, line) {
                return;
            }
            assert!(Instant::now() < deadline, "no line {line:?} in:\n{screen}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    run(tmux::type_literal("nier-1", "echo %NIER_EXTRA%;")).await;
    run(tmux::press("nier-1", "Enter")).await;
    shown("from the engine;").await;
    runner.run(tmux::load_buffer("b"), Some(b"echo pasted\n".to_vec())).await.unwrap();
    assert!(run(tmux::paste_buffer("b", "nier-1")).await.success);
    shown("pasted").await;
    assert!(run(tmux::kill_session("nier-1")).await.success);
    assert!(!run(tmux::has_session("nier-1")).await.success);
    assert!(!run(tmux::capture("nier-1")).await.success);
    assert!(client::call_at(&id, &Request::Shutdown).unwrap().ok);
}

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    out.write_all(format!("{line}\r\n").as_bytes()).and_then(|()| out.flush()).unwrap();
}

fn raw_console() {
    // SAFETY: the standard handles of a console program.
    unsafe {
        assert_ne!(SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), ENABLE_VIRTUAL_TERMINAL_INPUT), 0);
        assert_ne!(SetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING), 0);
    }
}

fn read_chunk() -> Vec<u8> {
    let mut buffer = [0u8; 4096];
    let n = std::io::stdin().lock().read(&mut buffer).unwrap();
    buffer[..n].to_vec()
}

fn raw_program(brackets: bool) {
    raw_console();
    say(if brackets { "\x1b[?2004h" } else { "\x1b[?2004l" });
    say("READY");
    loop {
        let chunk = read_chunk();
        say(&format!("got {}", hex::encode(chunk)));
    }
}

/// Prints each key press the console hands over, before any translation into bytes.
fn key_program() {
    // SAFETY: the standard input of a console program; each record is read into a valid place.
    unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE);
        assert_ne!(SetConsoleMode(input, 0), 0);
        say("READY");
        loop {
            let mut record: INPUT_RECORD = zeroed();
            let mut read = 0;
            assert_ne!(ReadConsoleInputW(input, &mut record, 1, &mut read), 0);
            if u32::from(record.EventType) == KEY_EVENT && record.Event.KeyEvent.bKeyDown != 0 {
                let key = record.Event.KeyEvent;
                say(&format!("key {:02x} {:x}", key.wVirtualKeyCode, key.dwControlKeyState & 3));
            }
        }
    }
}

/// Draws what the Claude Code screen shows around its input box, one state per key.
fn box_program() {
    raw_console();
    let rule = "─".repeat(200);
    let titled = format!("{} répétition ─", "─".repeat(187));
    let input = |state: &str, body: &str| format!("STATE {state}\r\n{titled}\r\n{body}\r\n{rule}\r\n  ⏵⏵ auto mode on");
    let print = |text: String| {
        let mut out = std::io::stdout().lock();
        out.write_all(text.as_bytes()).and_then(|()| out.flush()).unwrap();
    };
    print(format!("\x1b[2J\x1b[H● earlier answer\r\n\r\n{}", input("idle", "❯ héllo à l'élève ❯ déjà")));
    read_chunk();
    // Redraw in place, as the program does: up to the first line of the box, erase below, draw again.
    print(format!("\r\x1b[4A\x1b[J✻ Thinking… (3s · esc to interrupt)\r\n\r\n{}", input("busy", "❯ ")));
    read_chunk();
    print(format!("\x1b[?1049h\x1b[2J\x1b[H{}", input("alternate", "❯ première ligne\r\n  seconde ligne")));
    read_chunk();
    print("\x1b[?1049l".into());
}

fn helper_command(mode: &str) -> Command {
    let me = program_argv();
    let mut command = Command::new(&me[0]);
    command.args(&me[1..]).env("NIER_HELPER", mode);
    command
}

fn denied_calls() {
    let host = std::env::var("NIER_HELPER_HOST").unwrap();
    let victim = || "victim".to_string();
    let requests = [
        ("info", Request::Info),
        ("input", Request::Input { name: victim(), hex: hex::encode("echo typed-by-another\r") }),
        ("capture", Request::Capture { name: victim(), history: 0 }),
        ("shutdown", Request::Shutdown),
        ("owns", Request::Owns { pid: std::process::id() }),
    ];
    for (name, request) in requests {
        let answer = match client::call_at(&host, &request) {
            Ok(r) if r.code == Some(ErrorCode::Denied) && r.text.is_none() && r.proto.is_none() => "denied".to_string(),
            other => format!("{other:?}"),
        };
        say(&format!("reply {name} {answer}"));
    }
    // Connections that never send anything, one per pipe instance of the host.
    let silent: Vec<std::fs::File> = (0..16).map(|_| until("connected", || std::fs::OpenOptions::new().read(true).write(true).open(client::pipe_name(&host)).map_err(|e| e.to_string()))).collect();
    say(&format!("holding {}", silent.len()));
    std::mem::forget(silent);
}

fn start_a_host() {
    let host = std::env::var("NIER_HELPER_HOST").unwrap();
    let program = PathBuf::from(std::env::var_os("NIER_HELPER_PROGRAM").unwrap());
    client::start_from(&program, &host).unwrap();
    until("listening", || client::call_at(&host, &Request::Info).map_err(|e| e.to_string()));
    let cwd = program.parent().unwrap().to_string_lossy().into_owned();
    let request = Request::NewSession { name: "kept".into(), cwd, cols: 200, rows: 50, env: Vec::new(), argv: cmd() };
    assert!(client::call_at(&host, &request).unwrap().ok);
    say("STARTED");
}

fn print_environment() {
    let has = |name: &str| if std::env::var_os(name).is_some_and(|v| !v.is_empty()) { "present" } else { "absent" };
    say(&format!("secret={}", has(SECRET)));
    say(&format!("host={}", has("NIER_TERM_HOST")));
    say(&format!("profile={}", has("USERPROFILE")));
    say(&format!("path={}", has("PATH")));
    say(&format!("extra={}", std::env::var("NIER_EXTRA").unwrap_or_default()));
    say(&format!("probe={}", std::env::var("Path_Probe").unwrap_or_default()));
}

/// Not a test of its own: the program the sessions above run. Without `NIER_HELPER` it does nothing.
#[test]
fn child_process_entry() {
    let Ok(mode) = std::env::var("NIER_HELPER") else { return };
    say("");
    match mode.as_str() {
        "raw" => raw_program(false),
        "raw-brackets" => raw_program(true),
        "box" => box_program(),
        "keys" => key_program(),
        "lines" => {
            (1..=120).for_each(|n| say(&format!("line {n:03}")));
            say(&format!("{}{}", "a".repeat(200), "b".repeat(50)));
        }
        "env" => print_environment(),
        "args" => std::env::args().skip_while(|a| a != "--").skip(1).for_each(|a| say(&format!("arg ={}", hex::encode(a)))),
        "call" => denied_calls(),
        "starter" => start_a_host(),
        "tree" => {
            let me = program_argv();
            let middle = Command::new("cmd").args(["/d", "/c"]).args(&me).env("NIER_HELPER", "leaf").spawn().unwrap();
            say(&format!("middle {}", middle.id()));
            let detached = helper_command("sleep").creation_flags(DETACHED_PROCESS).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            say(&format!("detached {}", detached.id()));
        }
        "leaf" => say(&format!("leaf {}", std::process::id())),
        "orphan" => {
            raw_console();
            let detached = helper_command("sleep").creation_flags(DETACHED_PROCESS).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            say(&format!("detached {}", detached.id()));
            read_chunk();
            std::process::exit(0);
        }
        _ => {}
    }
    if mode != "box" {
        say("DONE");
    }
    std::thread::sleep(Duration::from_secs(600));
}
