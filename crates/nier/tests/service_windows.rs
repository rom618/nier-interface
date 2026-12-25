//! The supervisor `nierw.exe` and `nier service`, with a fake server in a profile folder of each test.
#![cfg(windows)]

use nier::cli::win::service::{Verb, parse as parse_verb};
use nier::cli::win::setup::processes_under;
use nier::cli::win::supervisor::env::parse as parse_env;
use nier::platform::{files, proc, service};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const NIERW: &str = env!("CARGO_BIN_EXE_nierw");
const NIER: &str = env!("CARGO_BIN_EXE_nier");

fn until<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(found) = probe() {
            return found;
        }
        assert!(Instant::now() < deadline, "still waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pause(seconds: u64) {
    std::thread::sleep(Duration::from_secs(seconds));
}

fn alive(pid: u32) -> bool {
    proc::start_time(pid).is_some()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// A profile folder with a release that holds the fake server.
struct Profile {
    supervisors: Vec<Child>,
    dir: tempfile::TempDir,
}

impl Profile {
    fn new(env_file: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let profile = Self { supervisors: Vec::new(), dir };
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_server.rs");
        let release = profile.release("b1");
        std::fs::create_dir_all(&release).unwrap();
        let built = Command::new("rustc").args(["--edition", "2024"]).arg(source).arg("-o").arg(release.join("nier.exe")).status().unwrap();
        assert!(built.success());
        files::replace_dir_link(&release, &profile.lib().join("current")).unwrap();
        profile.env_file(env_file);
        profile
    }

    fn home(&self) -> &Path {
        self.dir.path()
    }

    fn lib(&self) -> PathBuf {
        self.home().join(r".local\lib\nier")
    }

    fn release(&self, build: &str) -> PathBuf {
        self.lib().join("releases").join(build)
    }

    fn state(&self) -> PathBuf {
        self.home().join(r".local\state\nier")
    }

    fn env_file(&self, text: &str) {
        let dir = self.home().join(r".config\nier");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nier.env"), text).unwrap();
    }

    fn seen(&self, name: &str) -> String {
        read(&self.home().join("fake").join(name))
    }

    fn value(&self, name: &str) -> String {
        let env = self.seen("env.txt");
        env.lines().find_map(|l| l.strip_prefix(&format!("{name}="))).unwrap_or_default().to_string()
    }

    fn log(&self) -> String {
        read(&self.state().join(r"logs\serve.log"))
    }

    /// The PID of each server started so far.
    fn starts(&self) -> Vec<u32> {
        self.seen("starts.log").lines().filter_map(|l| l.split('|').next()?.parse().ok()).collect()
    }

    fn server(&self, count: usize) -> u32 {
        until(&format!("start number {count} of the server"), || self.starts().get(count - 1).copied())
    }

    fn supervise(&mut self) -> usize {
        let child = Command::new(NIERW).env("USERPROFILE", self.home()).env("FAKE_OUTER", "from-the-launcher").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        self.supervisors.push(child);
        self.supervisors.len() - 1
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = service::command(NIER, args);
        command.env("USERPROFILE", self.home()).stdin(Stdio::null());
        command
    }

    fn nier(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.nier(args);
        assert!(out.status.success(), "{args:?}: {}{}", String::from_utf8_lossy(&out.stderr), self.log());
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Waits until the supervisor answers, then returns the first server's PID.
    fn up(&mut self) -> u32 {
        self.supervise();
        let pid = self.server(1);
        self.ok(&["daemon-reload"]);
        pid
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = self.command(&["quit"]).output();
        for child in &mut self.supervisors {
            let _ = child.kill();
            let _ = child.wait();
        }
        // A server whose supervisor was killed above still runs: it holds its program in the folder to delete.
        // Found by its program: Windows soon gives the number of an ended server to another test's.
        for (pid, _) in processes_under(self.home()) {
            let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
        }
    }
}

#[test]
fn a_failed_server_is_restarted_after_five_seconds() {
    let mut profile = Profile::new("FAKE_MODE=crash\n");
    profile.supervise();
    profile.server(1);
    let first = Instant::now();
    profile.server(2);
    let gap = first.elapsed();
    assert!(gap > Duration::from_secs(4) && gap < Duration::from_secs(15), "{gap:?}");
    assert!(profile.log().contains("restart in 5s"), "{}", profile.log());
}

#[test]
fn a_server_that_ends_cleanly_is_not_restarted() {
    let mut profile = Profile::new("FAKE_MODE=exit0\n");
    profile.supervise();
    profile.server(1);
    pause(8);
    assert_eq!(profile.starts().len(), 1);
    assert!(!profile.nier(&["status"]).status.success());
    profile.ok(&["start", "nier"]);
    profile.server(2);
}

#[test]
fn a_stopped_server_stays_stopped_until_started() {
    let mut profile = Profile::new("");
    let pid = profile.up();
    profile.ok(&["stop", "nier"]);
    assert!(!alive(pid), "stop returns once the server has ended");
    pause(7);
    assert_eq!(profile.starts().len(), 1);
    let status = profile.nier(&["status"]);
    assert_eq!(status.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&status.stderr).contains("stopped"));
    profile.ok(&["start", "nier"]);
    assert!(alive(profile.server(2)));
}

#[test]
fn stop_cancels_a_planned_restart() {
    let mut profile = Profile::new("FAKE_MODE=crash\n");
    profile.supervise();
    profile.server(1);
    until("the failure", || profile.log().contains("restart in 5s").then_some(()));
    profile.ok(&["stop", "nier"]);
    pause(8);
    assert_eq!(profile.starts().len(), 1);
}

#[test]
fn a_second_supervisor_exits_and_leaves_the_first_alone() {
    let mut profile = Profile::new("");
    let pid = profile.up();
    let second = profile.supervise();
    let status = until("the second supervisor to exit", || profile.supervisors[second].try_wait().unwrap());
    assert!(status.success());
    assert!(profile.supervisors[0].try_wait().unwrap().is_none());
    assert!(alive(pid));
    profile.ok(&["daemon-reload"]);
    assert_eq!(profile.starts().len(), 1);
}

#[test]
fn the_server_outlives_its_supervisor_and_the_next_one_replaces_it() {
    let mut profile = Profile::new("");
    let old = profile.up();
    profile.supervisors[0].kill().unwrap();
    profile.supervisors[0].wait().unwrap();
    pause(1);
    assert!(alive(old), "the server must not die with the supervisor");
    profile.supervise();
    let new = profile.server(2);
    assert!(!alive(old) && alive(new));
    assert!(profile.log().contains("stopped the server left behind"));
}

#[test]
fn a_process_that_only_reuses_the_recorded_pid_is_left_alone() {
    let mut profile = Profile::new("");
    let mut other = Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
    let started = proc::start_time(other.id()).unwrap();
    std::fs::create_dir_all(profile.state().join("run")).unwrap();
    std::fs::write(profile.state().join(r"run\serve.pid"), format!("{} {}", other.id(), started - 1)).unwrap();
    profile.up();
    assert!(other.try_wait().unwrap().is_none(), "another process was ended");
    other.kill().unwrap();
    other.wait().unwrap();
}

#[test]
fn the_server_gets_the_unit_values_then_the_environment_file() {
    let mut profile = Profile::new("# comment\n; another\n\nFAKE_VALUE=\"C:\\Program Files\\x y\"\nNIER_MODEL='sonnet'\n");
    profile.up();
    let home = profile.home().to_string_lossy().into_owned();
    assert_eq!(profile.value("FAKE_VALUE"), r"C:\Program Files\x y");
    assert_eq!(profile.value("NIER_MODEL"), "sonnet");
    assert_eq!(profile.value("NIER_EFFORT"), "medium");
    assert_eq!(profile.value("NIER_HTTP"), "127.0.0.1:7340");
    assert_eq!(profile.value("NIER_TOPICS"), format!(r"{home}\.local\share\nier\topics"));
    assert_eq!(profile.value("NIER_SCRATCH"), format!(r"{home}\.cache\nier\topics"));
    assert_eq!(profile.value("USERPROFILE"), home);
    assert!(profile.value("PATH").starts_with(&format!(r"{home}\.local\bin;")), "{}", profile.value("PATH"));
    assert!(profile.value("PATH").to_lowercase().contains("system32"));
    assert_eq!(profile.value("FAKE_OUTER"), "-", "the launcher's own variables must not reach the server");
    profile.env_file("FAKE_VALUE=changed\n");
    profile.ok(&["daemon-reload"]);
    profile.ok(&["restart", "nier"]);
    profile.server(2);
    until("the new value", || (profile.value("FAKE_VALUE") == "changed").then_some(()));
    assert_eq!(profile.value("NIER_MODEL"), "opus");
}

#[test]
fn the_updater_verbs_work_from_an_update_the_supervisor_started() {
    let mut profile = Profile::new(&format!("FAKE_NIER={NIER}\n"));
    let first = profile.up();
    let fresh = profile.release("b2");
    std::fs::create_dir_all(&fresh).unwrap();
    std::fs::copy(profile.release("b1").join("nier.exe"), fresh.join("nier.exe")).unwrap();
    files::replace_dir_link(&fresh, &profile.lib().join("current")).unwrap();
    profile.ok(&["start", "--no-block", "nier-update.service"]);
    let update = until("the update to finish", || Some(profile.seen("update.log")).filter(|l| l.contains("done")));
    for line in ["daemon-reload Some(0)", "restart nier Some(0)", "stop nier Some(0)", "start nier Some(0)"] {
        assert!(update.contains(line), "{line}: {update}");
    }
    assert!(!alive(first));
    // The `stop` can end the second server before it wrote its line: two or three lines are seen.
    until("a live server after the update", || profile.starts().last().copied().filter(|pid| *pid != first && alive(*pid)));
    let starts = profile.seen("starts.log");
    assert!(starts.lines().last().is_some_and(|l| l.contains(r"|serve|") && l.ends_with(r"releases\b2\nier.exe")), "{starts}");
}

#[test]
fn no_secret_of_the_environment_file_reaches_a_log_or_a_command_line() {
    let secret = "s3cr3t-value-0123456789";
    let mut profile = Profile::new(&format!("FAKE_SECRET={secret}\nnot a setting {secret}\nFAKE_MODE=crash\n"));
    profile.supervise();
    profile.server(2);
    assert_eq!(profile.value("secret_length"), secret.len().to_string(), "the server does get it");
    let log = profile.log();
    assert!(log.contains("nier.env line 2 ignored"), "{log}");
    assert!(log.contains("fake server up") && log.contains("fake server errors"), "{log}");
    assert!(!log.contains(secret));
    assert!(!profile.seen("starts.log").contains(secret));
}

#[test]
fn a_log_that_cannot_be_written_stops_nothing() {
    let mut profile = Profile::new("");
    std::fs::create_dir_all(profile.state()).unwrap();
    std::fs::write(profile.state().join("logs"), "a file where the folder goes").unwrap();
    let pid = profile.up();
    assert!(alive(pid));
    profile.ok(&["restart", "nier"]);
    assert!(alive(profile.server(2)));
}

#[test]
fn a_large_log_is_turned_and_five_old_ones_are_kept() {
    let mut profile = Profile::new("");
    let logs = profile.state().join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("serve.log"), vec![b'x'; 10 * 1024 * 1024 + 1]).unwrap();
    for n in 1..=5 {
        std::fs::write(logs.join(format!("serve.log.{n}")), n.to_string()).unwrap();
    }
    profile.up();
    assert_eq!(std::fs::metadata(logs.join("serve.log.1")).unwrap().len(), 10 * 1024 * 1024 + 1);
    assert_eq!(read(&logs.join("serve.log.2")), "1");
    assert_eq!(read(&logs.join("serve.log.5")), "4");
    assert!(!logs.join("serve.log.6").exists());
    assert!(profile.log().len() < 4096);
}

#[test]
fn an_interrupted_switch_of_releases_is_finished() {
    let mut profile = Profile::new("");
    std::fs::rename(profile.lib().join("current"), profile.lib().join("current.new")).unwrap();
    profile.up();
    assert!(profile.lib().join("current").join("nier.exe").is_file());
    assert!(!profile.lib().join("current.new").exists());
}

#[test]
fn status_asks_the_health_route() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut profile = Profile::new(&format!("NIER_HTTP=127.0.0.1:{port}\nFAKE_MODE=listen\n"));
    let pid = profile.up();
    let out = until("a healthy status", || Some(profile.nier(&["status"])).filter(|o| o.status.success()));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(&format!("running (pid {pid})")) && text.contains("health: ok"), "{text}");
    profile.env_file(&format!("NIER_HTTP=127.0.0.1:{port}\n"));
    profile.ok(&["restart", "nier"]);
    profile.server(2);
    let silent = profile.nier(&["status"]);
    assert_eq!(silent.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&silent.stderr).contains("no answer"));
}

#[test]
fn start_brings_up_the_supervisor_and_quit_ends_it() {
    let profile = Profile::new("");
    profile.ok(&["stop", "nier"]);
    profile.ok(&["daemon-reload"]);
    assert_eq!(profile.nier(&["status"]).status.code(), Some(1));
    // `output` returns only if the supervisor did not inherit the pipes of the command that started it.
    profile.ok(&["start", "nier"]);
    let pid = profile.server(1);
    profile.ok(&["start", "nier"]);
    assert_eq!(profile.starts(), [pid]);
    profile.ok(&["quit"]);
    assert!(!alive(pid));
    until("the supervisor to leave", || String::from_utf8_lossy(&profile.nier(&["status"]).stderr).contains("not running").then_some(()));
    profile.ok(&["restart", "nier"]);
    assert!(alive(profile.server(2)));
}

#[test]
fn the_environment_file_cases() {
    let text = "\u{feff}# c\n ; d\nA=1\n  B = \"two words\" \nC='x # y'\nD=C:\\dir\\sub\\\nE=\nF=a=b\nbroken\n9X=1\n=2\nG=\"open\n";
    let (vars, ignored) = parse_env(text);
    let expected = [("A", "1"), ("B", "two words"), ("C", "x # y"), ("D", "C:\\dir\\sub\\"), ("E", ""), ("F", "a=b"), ("G", "\"open")];
    assert_eq!(vars, expected.map(|(k, v)| (k.to_string(), v.to_string())));
    assert_eq!(ignored, [9, 10, 11]);
}

#[test]
fn the_verbs_of_the_updater_are_understood() {
    let verb = |line: &str| parse_verb(&line.split(' ').map(String::from).collect::<Vec<_>>());
    assert_eq!(verb("daemon-reload"), Ok(Verb::DaemonReload));
    assert_eq!(verb("restart nier"), Ok(Verb::Restart));
    assert_eq!(verb("stop nier"), Ok(Verb::Stop));
    assert_eq!(verb("start nier"), Ok(Verb::Start));
    assert_eq!(verb("start --no-block nier-update.service"), Ok(Verb::Update));
    assert!(verb("restart other").is_err() && verb("enable nier").is_err());
}
