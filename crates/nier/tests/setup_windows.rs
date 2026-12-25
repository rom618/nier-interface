//! `nier setup` and `install.ps1`, each test in a profile folder, a registry key and a port of its own.
#![cfg(windows)]

use nier::cli::win::setup::registry::{ADDED_PATH_VALUE, ENVIRONMENT_KEY, PATH_VALUE, REG_EXPAND_SZ, REG_SZ, RUN_KEY, Registry, UNINSTALL_KEY};
use nier::cli::win::setup::{Command as Setup, FEED_URL, parse, processes_under};
use nier::platform::{files, shell};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

const NIER: &str = env!("CARGO_BIN_EXE_nier");
const NIERW: &str = env!("CARGO_BIN_EXE_nierw");
const ARCHIVE: &str = "nier-windows-x86_64.tar.gz";
const SECRET: &str = "s3cr3t-value-0123456789";

/// One at a time: setup looks at the processes of the whole user, the fake `claude` of another test included.
static SERIAL: Mutex<()> = Mutex::new(());

const FAKE_CLAUDE: &str = r#"
fn main() {
    let file = std::path::PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join("mcp.txt");
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["mcp", "get", "nier"] => match std::fs::read_to_string(&file) {
            Ok(command) => println!("nier:\n  Command: {command}"),
            Err(_) => std::process::exit(1),
        },
        ["mcp", "add", "-s", "user", "nier", "--", program, "mcp"] => std::fs::write(&file, program).unwrap(),
        ["mcp", "remove", "nier", "-s", "user"] => std::fs::remove_file(&file).unwrap(),
        ["--version"] => println!("9.9.9 (Claude Code)"),
        _ => std::process::exit(2),
    }
}
"#;

const BROKEN_SERVER: &str = "fn main() { std::process::exit(1) }";

/// The server of a later release: it answers the health route with the build written beside it.
const NEXT_SERVER: &str = r#"
use std::io::{Read, Write};
fn main() {
    if std::env::args().nth(1).as_deref() != Some("serve") {
        std::process::exit(2);
    }
    let build = std::fs::read_to_string(std::env::current_exe().unwrap().with_file_name("BUILD")).unwrap();
    let listener = std::net::TcpListener::bind(std::env::var("NIER_HTTP").unwrap()).unwrap();
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let _ = stream.read(&mut [0u8; 4096]);
        let body = format!("{{\"ok\":true,\"build\":\"{}\"}}", build.trim());
        let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
    }
}
"#;

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn until<T>(what: &str, wait: u64, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(wait);
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(Instant::now() < deadline, "still waiting for {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn compile(dir: &Path, name: &str, source: &str) -> PathBuf {
    let (code, out) = (dir.join(format!("{name}.rs")), dir.join(format!("{name}.exe")));
    std::fs::write(&code, source).unwrap();
    let built = Command::new("rustc").args(["--edition", "2024"]).arg(code).arg("-o").arg(&out).status().unwrap();
    assert!(built.success());
    out
}

fn fake_claude() -> &'static Path {
    static BUILT: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &BUILT
        .get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            let program = compile(dir.path(), "claude", FAKE_CLAUDE);
            (dir, program)
        })
        .1
}

/// The status and body of `/api/health`.
fn health(port: u16) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    stream.write_all(format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let status = answer.split_whitespace().nth(1)?.parse().ok()?;
    Some((status, answer.split_once("\r\n\r\n")?.1.to_string()))
}

fn healthy(port: u16, build: &str) -> bool {
    health(port).is_some_and(|(status, body)| status == 200 && body.contains(&format!("\"{build}\"")))
}

/// The output goes to a file: a pipe would stay open as long as anything Nier started lives.
fn run(command: &mut Command) -> (bool, String) {
    let log = tempfile::NamedTempFile::new().unwrap();
    let file: File = log.reopen().unwrap();
    let mut child = command.stdin(Stdio::null()).stderr(file.try_clone().unwrap()).stdout(file).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(180);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("{command:?} did not end: {}", read(log.path()));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    (status.success(), String::from_utf8_lossy(&std::fs::read(log.path()).unwrap()).into_owned())
}

/// A release folder, or the archive unpacked: `nier`, `nierw`, a client that is `cmd.exe` and the build.
fn package(dir: &Path, build: &str, nier: &Path) -> PathBuf {
    let out = dir.join(format!("package-{build}"));
    std::fs::create_dir_all(out.join("web")).unwrap();
    std::fs::copy(nier, out.join("nier.exe")).unwrap();
    std::fs::copy(NIERW, out.join("nierw.exe")).unwrap();
    std::fs::copy(std::env::var_os("ComSpec").unwrap(), out.join("nier-client.exe")).unwrap();
    std::fs::write(out.join("web/index.html"), "<p>nier</p>").unwrap();
    std::fs::write(out.join("BUILD"), format!("{build}\n")).unwrap();
    out
}

/// The archive and its checksum, as a release publishes them.
fn archive(package: &Path, dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let out = dir.join(ARCHIVE);
    assert!(shell::tar().arg("-czf").arg(&out).arg("-C").arg(package).arg(".").status().unwrap().success());
    std::fs::write(dir.join(format!("{ARCHIVE}.sha256")), format!("{}  {ARCHIVE}\n", sum(&out))).unwrap();
    out
}

fn sum(path: &Path) -> String {
    hex::encode(Sha256::digest(std::fs::read(path).unwrap()))
}

type Feed = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// A web server of the files put in the map.
fn serve() -> (String, Feed) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let feed = Feed::default();
    let files = feed.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 4096];
            let n = stream.read(&mut request).unwrap_or(0);
            let path = String::from_utf8_lossy(&request[..n]).split_whitespace().nth(1).unwrap_or_default().to_string();
            let body = files.lock().unwrap().get(&path).cloned();
            let status = if body.is_some() { "200 OK" } else { "404 Not Found" };
            let body = body.unwrap_or_default();
            let _ = stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (url, feed)
}

struct Profile {
    dir: tempfile::TempDir,
    home: PathBuf,
    root: String,
    port: u16,
}

impl Profile {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = tempfile::tempdir().unwrap();
        // A space and an accent, as many user names have.
        let home = dir.path().join("Pro filé");
        std::fs::create_dir_all(&home).unwrap();
        let root = format!(r"Software\NierTest\{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        Self { dir, home, root, port }
    }

    fn at(&self, below: &str) -> PathBuf {
        self.home.join(below)
    }

    fn lib(&self) -> PathBuf {
        self.at(r".local\lib\nier")
    }

    fn shortcut(&self) -> PathBuf {
        self.at(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Nier.lnk")
    }

    fn registry(&self) -> Registry {
        Registry::rooted(&self.root)
    }

    fn value(&self, key: &str, name: &str) -> Option<String> {
        self.registry().text(key, name).unwrap()
    }

    fn path(&self) -> Option<(u32, String)> {
        self.registry().get(ENVIRONMENT_KEY, PATH_VALUE).unwrap()
    }

    fn settings(&self, lines: &str) {
        std::fs::create_dir_all(self.at(r".config\nier")).unwrap();
        std::fs::write(self.at(r".config\nier\nier.env"), format!("NIER_HTTP=127.0.0.1:{}\n{lines}", self.port)).unwrap();
    }

    fn env_file(&self) -> String {
        read(&self.at(r".config\nier\nier.env"))
    }

    fn with_claude(&self) {
        std::fs::create_dir_all(self.at(r".local\bin")).unwrap();
        std::fs::copy(fake_claude(), self.at(r".local\bin\claude.exe")).unwrap();
    }

    fn command(&self, program: impl AsRef<Path>) -> Command {
        let mut command = Command::new(program.as_ref());
        command.env("USERPROFILE", &self.home).env("APPDATA", self.at(r"AppData\Roaming")).env("NIER_SETUP_REGISTRY", &self.root);
        command
    }

    fn nier(&self, args: &[&str]) -> (bool, String) {
        run(self.command(NIER).args(args))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (ok, out) = self.nier(args);
        assert!(ok, "{args:?}: {out}\n{}", self.log("serve"));
        out
    }

    fn log(&self, name: &str) -> String {
        read(&self.at(&format!(r".local\state\nier\logs\{name}.log")))
    }

    fn install(&self, package: &Path, args: &[&str]) -> (bool, String) {
        run(self.command(package.join("nier.exe")).args(["setup", "install", "--from"]).arg(package).args(args))
    }

    fn installed(&self, package: &Path, args: &[&str]) -> String {
        let (ok, out) = self.install(package, args);
        assert!(ok, "{out}\n{}", self.log("serve"));
        out
    }

    fn assert_uninstalled(&self) {
        assert!(!self.lib().exists(), "{:?}", std::fs::read_dir(self.lib()).map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>()));
        assert!(!self.at(r".local\bin\nier.cmd").exists() && !self.shortcut().exists());
        assert_eq!(self.value(RUN_KEY, "Nier"), None);
        assert_eq!(self.value(UNINSTALL_KEY, "DisplayName"), None);
        assert_eq!(processes_under(&self.home), []);
        assert!(health(self.port).is_none(), "a server still answers");
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = run(self.command(NIER).args(["service", "quit"]));
        for (pid, _) in processes_under(&self.home) {
            let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
        }
        let _ = Command::new("reg").args(["delete", &format!(r"HKCU\{}", self.root), "/f"]).output();
    }
}

fn actions(out: &str) -> Vec<&str> {
    out.lines().filter(|l| !l.starts_with("note: ")).collect()
}

#[test]
fn the_words_of_setup() {
    let words = |line: &str| parse(&line.split_whitespace().map(String::from).collect::<Vec<_>>());
    let Ok(Setup::Install(o)) = words("install --from x --update-url http://h/f/ --no-desktop --no-mcp --dry-run") else { panic!() };
    assert_eq!((o.from.as_deref(), o.update_url.as_deref(), o.desktop, o.mcp, o.dry_run), (Some(Path::new("x")), Some("http://h/f"), false, Some(false), true));
    let Ok(Setup::Install(o)) = words("install --mcp") else { panic!() };
    assert_eq!((o.from, o.desktop, o.mcp, o.dry_run), (None, true, Some(true), false));
    assert_eq!(words("uninstall --purge"), Ok(Setup::Uninstall { purge: true, after: None }));
    assert_eq!(words("uninstall --after 7"), Ok(Setup::Uninstall { purge: false, after: Some(7) }));
    assert_eq!(words("status"), Ok(Setup::Status));
    assert!(["", "install --from", "uninstall --all", "status x", "remove"].into_iter().all(|line| words(line).is_err()));
}

#[test]
fn a_dry_run_says_what_it_would_do_and_writes_nothing() {
    let _serial = serial();
    let profile = Profile::new();
    let package = package(profile.dir.path(), nier::BUILD_ID, Path::new(NIER));
    let out = profile.installed(&package, &["--dry-run", "--no-mcp"]);
    for line in ["would: install release", "would: point", "nierw.exe", "nier.cmd", "to your PATH", "would: add NIER_UPDATE_URL", "would: trust", "Start menu shortcut", "at login", "Settings > Apps", "would: start Nier", "dry run, nothing changed"] {
        assert!(out.contains(line), "{line}: {out}");
    }
    assert_eq!(std::fs::read_dir(&profile.home).unwrap().count(), 0, "{out}");
    assert_eq!((profile.path(), profile.value(RUN_KEY, "Nier"), profile.value(UNINSTALL_KEY, "DisplayName")), (None, None, None));
    assert!(health(profile.port).is_none());
}

#[test]
fn install_twice_status_then_uninstall_keeps_only_the_data_and_purge_removes_it() {
    let _serial = serial();
    let profile = Profile::new();
    let package = package(profile.dir.path(), nier::BUILD_ID, Path::new(NIER));
    profile.settings(&format!("# mine\nNIER_SECRET={SECRET}"));
    profile.with_claude();
    let before = r"%SystemRoot%\tools;C:\other\;";
    profile.registry().set_text(ENVIRONMENT_KEY, PATH_VALUE, REG_EXPAND_SZ, before).unwrap();

    let first = profile.installed(&package, &[]);
    assert!(first.contains(&format!("health: Nier answers, build {}", nier::BUILD_ID)), "{first}");
    assert!(healthy(profile.port, nier::BUILD_ID));
    let (lib, bin) = (profile.lib(), profile.at(r".local\bin"));
    for file in [r"current\nier.exe", "nierw.exe", "nier-client.exe", r"current\web\index.html"] {
        assert!(lib.join(file).is_file(), "{file}");
    }
    let (ok, help) = run(profile.command(bin.join("nier.cmd")).arg("--help"));
    assert!(ok && help.contains("usage: nier serve"), "{help}");
    assert_eq!(profile.path(), Some((REG_EXPAND_SZ, format!("{before}{};", bin.display()))));
    assert_eq!(profile.value(RUN_KEY, "Nier"), Some(format!("\"{}\"", lib.join("nierw.exe").display())));
    assert_eq!(profile.value(UNINSTALL_KEY, "InstallLocation"), Some(lib.display().to_string()));
    assert_eq!(profile.value(UNINSTALL_KEY, "UninstallString"), Some(format!("\"{}\" setup uninstall", lib.join(r"current\nier.exe").display())));
    let settings = profile.env_file();
    assert!(settings.starts_with(&format!("NIER_HTTP=127.0.0.1:{}\n# mine\nNIER_SECRET={SECRET}\n", profile.port)), "{settings}");
    assert!(settings.ends_with(&format!("NIER_UPDATE_URL={FEED_URL}\n")), "{settings}");
    assert!(files::is_private(&profile.at(r".config\nier\nier.env")).unwrap());
    assert!(files::is_private(&profile.at(r".local\state\nier\client-token")).unwrap());
    assert!(profile.shortcut().is_file());
    let claude_json: serde_json::Value = serde_json::from_str(&read(&profile.at(".claude.json"))).unwrap();
    for folder in [r".local\share\nier\topics", r".cache\nier\topics", r".cache\nier\repos"] {
        assert_eq!(claude_json["projects"][profile.at(folder).to_str().unwrap()]["hasTrustDialogAccepted"], true, "{folder}: {claude_json}");
    }
    assert_eq!(read(&profile.at("mcp.txt")), lib.join(r"current\nier.exe").display().to_string());

    let second = profile.installed(&package, &[]);
    assert_eq!(actions(&second), ["nothing to change"], "{second}");
    assert_eq!(profile.path(), Some((REG_EXPAND_SZ, format!("{before}{};", bin.display()))));
    assert_eq!(profile.env_file(), settings);

    let status = profile.ok(&["setup", "status"]);
    for line in ["installed: release", "server: running (pid", &format!("health: ok, build {}", nier::BUILD_ID), "terminal host:", "9.9.9 (Claude Code)", "mcp nier: registered", "python 3:", "webview2:", "starts at login: yes", "in Settings > Apps: yes", "Start menu shortcut: yes", r"PATH has %USERPROFILE%\.local\bin: yes"] {
        assert!(status.contains(line), "{line}: {status}");
    }
    assert!(!status.contains("trust %USERPROFILE%\\.cache\\nier\\repos: no"), "{status}");

    let out = profile.ok(&["setup", "uninstall"]);
    profile.assert_uninstalled();
    assert!(!profile.at("mcp.txt").exists(), "{out}");
    // Claude Code lives in the folder setup added: taking it out of PATH would lose the command `claude`.
    assert!(out.contains("stays in your PATH") && bin.join("claude.exe").is_file(), "{out}");
    for kept in [r".local\share\nier\nier.db", r".config\nier\nier.env", r".local\state\nier\client-token", r".local\share\nier\topics", ".claude.json"] {
        assert!(profile.at(kept).exists(), "{kept}: {out}");
    }
    let purged = profile.ok(&["setup", "uninstall", "--purge"]);
    assert!(!purged.contains("Settings > Apps"), "{purged}");
    for gone in [r".local\share\nier", r".cache\nier", r".config\nier", r".local\state\nier"] {
        assert!(!profile.at(gone).exists(), "{gone}: {purged}");
    }
    assert!(profile.at(".claude.json").is_file() && bin.join("claude.exe").is_file());
    for text in [&first, &second, &status, &out, &purged] {
        assert!(!text.contains(SECRET), "{text}");
    }
}

fn temporary_copies() -> Vec<PathBuf> {
    let entries = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
    entries.map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("nier-uninstall-"))).collect()
}

#[test]
fn uninstall_run_by_the_installed_program_removes_it_and_puts_path_back() {
    let _serial = serial();
    let profile = Profile::new();
    let package = package(profile.dir.path(), nier::BUILD_ID, Path::new(NIER));
    profile.settings("");
    let before = r"C:\keep;%USERPROFILE%\other";
    profile.registry().set_text(ENVIRONMENT_KEY, PATH_VALUE, REG_SZ, before).unwrap();
    profile.installed(&package, &["--no-mcp", "--no-desktop"]);
    assert!(!profile.shortcut().exists());
    assert_eq!(profile.value(UNINSTALL_KEY, ADDED_PATH_VALUE), Some(profile.at(r".local\bin").display().to_string()));
    assert_eq!(profile.path().unwrap().0, REG_SZ);

    let (ok, out) = run(profile.command(profile.lib().join(r"current\nier.exe")).args(["setup", "uninstall"]));
    assert!(ok, "{out}");
    until("the copy to finish", 60, || (profile.value(UNINSTALL_KEY, "DisplayName").is_none() && processes_under(&profile.home).is_empty()).then_some(()));
    profile.assert_uninstalled();
    assert_eq!(profile.path(), Some((REG_SZ, before.to_string())));
    assert!(profile.at(r".local\share\nier\nier.db").is_file());
    until("the temporary copy to go", 30, || temporary_copies().is_empty().then_some(()));
}

#[test]
fn what_is_not_niers_is_left_alone() {
    let _serial = serial();
    let profile = Profile::new();
    let package = package(profile.dir.path(), nier::BUILD_ID, Path::new(NIER));
    profile.settings("NIER_UPDATE_URL=http://mine.invalid/feed\n");
    let other = r#""C:\Windows\notepad.exe""#;
    profile.registry().set_text(RUN_KEY, "Nier", REG_SZ, other).unwrap();
    profile.registry().set_text(UNINSTALL_KEY, "InstallLocation", REG_SZ, r"C:\elsewhere").unwrap();
    for (file, text) in [(profile.at(r".local\bin\nier.cmd"), "@echo mine\r\n"), (profile.shortcut(), "not a shortcut"), (profile.lib().join("mine.txt"), "mine")] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let mine = [profile.at(r".local\bin\nier.cmd"), profile.shortcut(), profile.lib().join("mine.txt")];
    let unchanged = |step: &str| {
        assert_eq!(mine.each_ref().map(|f| read(f)), ["@echo mine\r\n", "not a shortcut", "mine"], "{step}");
        assert_eq!(profile.value(RUN_KEY, "Nier").as_deref(), Some(other), "{step}");
        assert_eq!(profile.value(UNINSTALL_KEY, "InstallLocation").as_deref(), Some(r"C:\elsewhere"), "{step}");
        assert_eq!(profile.value(UNINSTALL_KEY, "DisplayName"), None, "{step}");
    };
    let out = profile.installed(&package, &["--no-mcp", "--update-url", "http://other.invalid"]);
    unchanged("install");
    for note in ["is not Nier's", "Start menu shortcut Nier.lnk starts another program", "login entry named Nier", "belongs to another folder", "kept the file's value"] {
        assert!(out.contains(note), "{note}: {out}");
    }
    assert!(profile.env_file().contains("http://mine.invalid/feed") && !profile.env_file().contains("other.invalid"));
    let out = profile.ok(&["setup", "uninstall"]);
    unchanged("uninstall");
    assert!(out.contains("holds other files"), "{out}");
    assert!(!profile.lib().join("releases").exists() && !profile.lib().join("nierw.exe").exists());
    assert_eq!(processes_under(&profile.home), []);
}

/// `install.ps1` as a person runs it, under one PowerShell.
fn script(profile: &Profile, powershell: &str, args: &[&std::ffi::OsStr]) -> (bool, String) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\install.ps1");
    let mut command = profile.command(powershell);
    // The CI step runs in pwsh, whose module path Windows PowerShell cannot use.
    command.env_remove("PSModulePath").args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(dunce::canonicalize(script).unwrap()).args(args);
    run(&mut command)
}

fn install_with(powershell: &str) {
    let profile = Profile::new();
    let dir = profile.dir.path().to_path_buf();
    let package = package(&dir, nier::BUILD_ID, Path::new(NIER));
    let file = archive(&package, &dir.join("release é"));
    profile.settings("");
    let flag = std::ffi::OsStr::new;

    let good = read(&file.with_extension("gz.sha256"));
    std::fs::write(file.with_extension("gz.sha256"), format!("{}  {ARCHIVE}\n", "0".repeat(64))).unwrap();
    let (ok, out) = script(&profile, powershell, &[flag("-Archive"), file.as_os_str()]);
    assert!(!ok && out.contains("sha256 mismatch"), "{powershell}: {out}");
    assert!(!profile.lib().exists() && profile.value(RUN_KEY, "Nier").is_none());
    std::fs::write(file.with_extension("gz.sha256"), &good).unwrap();

    let (ok, out) = script(&profile, powershell, &[flag("-Archive"), file.as_os_str(), flag("-NoMcp")]);
    assert!(ok, "{powershell}: {out}\n{}", profile.log("serve"));
    assert!(healthy(profile.port, nier::BUILD_ID), "{powershell}: {out}");
    assert!(profile.env_file().contains(&format!("NIER_UPDATE_URL={FEED_URL}")));
    profile.ok(&["setup", "uninstall", "--purge"]);
    profile.assert_uninstalled();

    // As the one line of the README runs it, with no script file: `irm ... | iex`.
    let (url, feed) = serve();
    let publish = |name: &str| feed.lock().unwrap().insert(format!("/{name}"), std::fs::read(file.with_file_name(name)).unwrap());
    let one_line = |url: &str| {
        let install = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\install.ps1");
        let code = format!("try {{ Invoke-Expression ([IO.File]::ReadAllText($env:NIER_TEST_SCRIPT).Replace('{FEED_URL}', $env:NIER_TEST_FEED)) }} catch {{ Write-Output \"caught $_\" }}; Write-Output 'shell still open'");
        let mut command = profile.command(powershell);
        command.env_remove("PSModulePath").env("NIER_TEST_SCRIPT", dunce::canonicalize(install).unwrap()).env("NIER_TEST_FEED", url);
        run(command.args(["-NoProfile", "-NonInteractive", "-Command", &code])).1
    };
    let out = one_line(&url);
    assert!(out.contains("could not download") && out.contains("caught Nier was not installed") && out.contains("shell still open"), "{powershell}: {out}");
    publish(ARCHIVE);
    publish(&format!("{ARCHIVE}.sha256"));
    profile.settings("");
    let out = one_line(&url);
    assert!(out.contains("health: Nier answers") && out.contains("shell still open") && !out.contains("caught"), "{powershell}: {out}\n{}", profile.log("serve"));
    assert!(healthy(profile.port, nier::BUILD_ID));
    profile.ok(&["setup", "uninstall", "--purge"]);
    profile.assert_uninstalled();
    profile.settings("");

    // The download, from a feed of its own.
    let slash = format!("{url}/");
    let (ok, out) = script(&profile, powershell, &[flag("-Url"), flag(&slash), flag("-DryRun"), flag("-NoMcp")]);
    assert!(ok && out.contains("would: install release") && !profile.lib().exists(), "{powershell}: {out}");
    feed.lock().unwrap().clear();
    let (ok, out) = script(&profile, powershell, &[flag("-Url"), flag(&slash)]);
    assert!(!ok && out.contains("could not download"), "{powershell}: {out}");
    // A failure of setup itself is the script's failure.
    std::fs::remove_file(package.join("nierw.exe")).unwrap();
    let broken = archive(&package, &dir.join("broken"));
    let (ok, out) = script(&profile, powershell, &[flag("-Archive"), broken.as_os_str()]);
    assert!(!ok && out.contains("holds no nierw.exe"), "{powershell}: {out}");
}

#[test]
fn install_ps1_under_windows_powershell() {
    let _serial = serial();
    install_with("powershell.exe");
}

#[test]
fn install_ps1_under_pwsh() {
    let _serial = serial();
    install_with("pwsh.exe");
}

/// Publishes a release holding `nier` and programs that differ from the installed ones.
fn publish(feed: &Feed, dir: &Path, build: &str, nier: &Path) -> PathBuf {
    let package = package(dir, build, nier);
    for name in ["nierw.exe", "nier-client.exe"] {
        // Bytes after the end of a program do not change what it does.
        std::fs::OpenOptions::new().append(true).open(package.join(name)).unwrap().write_all(build.as_bytes()).unwrap();
    }
    let file = archive(&package, &dir.join(format!("feed-{build}")));
    let latest = serde_json::json!({"build": build, "commit": "c", "subject": "s", "sha256": sum(&file), "committed_at": nier::build_time() + 1000});
    let mut feed = feed.lock().unwrap();
    feed.insert("/latest-windows.json".into(), latest.to_string().into_bytes());
    feed.insert(format!("/{ARCHIVE}"), std::fs::read(file).unwrap());
    package
}

/// Asks the supervisor what the server asks it on `POST /api/update`, then waits for the end of the update.
fn update(profile: &Profile, build: &str) -> serde_json::Value {
    let (ok, out) = run(profile.command(profile.lib().join(r"current\nier.exe")).args(["service", "start", "--no-block", "nier-update.service"]));
    assert!(ok, "{out}");
    until(&format!("the update to {build}"), 200, || {
        let state: serde_json::Value = serde_json::from_str(&read(&profile.lib().join("update-state.json"))).ok()?;
        (state["build"] == build && state["state"] != "running").then_some(state)
    })
}

#[test]
fn an_update_that_fails_rolls_back_and_the_next_one_replaces_the_running_programs() {
    let _serial = serial();
    let profile = Profile::new();
    let dir = profile.dir.path().to_path_buf();
    let (url, feed) = serve();
    profile.settings("");
    profile.installed(&package(&dir, nier::BUILD_ID, Path::new(NIER)), &["--no-mcp", "--update-url", &url]);

    publish(&feed, &dir, "broken000001", &compile(&dir, "broken", BROKEN_SERVER));
    let state = update(&profile, "broken000001");
    assert_eq!((state["state"].as_str(), state["step"].as_str()), (Some("rolled_back"), Some("health")), "{state}\n{}", profile.log("update"));
    until("the old server", 60, || healthy(profile.port, nier::BUILD_ID).then_some(()));
    assert_eq!(read(&profile.lib().join(r"current\BUILD")).trim(), nier::BUILD_ID);
    assert_eq!(std::fs::read(profile.lib().join("nierw.exe")).unwrap(), std::fs::read(NIERW).unwrap(), "a release that failed leaves the supervisor alone");

    let next = publish(&feed, &dir, "newer0000001", &compile(&dir, "next", NEXT_SERVER));
    let client_file = profile.lib().join("nier-client.exe");
    let mut client = profile.command(&client_file).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let state = update(&profile, "newer0000001");
    let still_running = client.try_wait().unwrap().is_none();
    let _ = client.kill();
    let _ = client.wait();
    assert_eq!(state["state"], "done", "{state}\n{}", profile.log("update"));
    assert!(still_running, "the client that ran during the update was ended");
    assert!(healthy(profile.port, "newer0000001"));
    for (installed, published) in [("nier-client.exe", "nier-client.exe"), ("nierw.exe", "nierw.exe"), (r"current\nier.exe", "nier.exe")] {
        assert_eq!(std::fs::read(profile.lib().join(installed)).unwrap(), std::fs::read(next.join(published)).unwrap(), "{installed}");
    }
    until("the log to say the supervisor is the old one", 10, || profile.log("update").contains("nierw.exe replaced").then_some(()));

    profile.ok(&["setup", "uninstall"]);
    profile.assert_uninstalled();
}
