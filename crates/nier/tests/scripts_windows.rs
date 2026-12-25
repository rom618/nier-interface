#![cfg(windows)]
mod common;
use nier::error::ServiceError;
use nier::platform::shell::{self, OpenAction};
use nier::services::{topic_bundle, topic_files};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ACCENTS: &str = "été à ça Ω";
const AWKWARD: &str = "a b é & ^ %PATH% (x)";

struct Ran {
    code: Option<String>,
    log: String,
}

/// `nier script-run` as the server starts it: the log is its standard output.
fn script_run(dir: &Path, script: &Path, more: &[&str], env: &[(&str, &str)]) -> Ran {
    let (end, log) = (dir.join("run.end"), dir.join("run.log"));
    let _ = std::fs::remove_file(&end);
    let out = std::fs::File::create(&log).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_nier"))
        .arg("script-run")
        .arg("--end")
        .arg(&end)
        .arg("--log")
        .arg(&log)
        .args(more)
        .arg("--")
        .arg(script)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .status()
        .unwrap();
    let code = std::fs::read_to_string(&end).ok();
    assert_eq!(code, status.code().map(|c| c.to_string()), "the result file holds the exit code");
    let log = String::from_utf8(std::fs::read(&log).unwrap()).expect("the log is UTF-8");
    Ran { code, log }
}

fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

fn awkward() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    // The runner's TEMP is a short 8.3 name, which PowerShell spells out.
    let dir = nier::platform::dirs::canonical(root.path()).unwrap().join(AWKWARD);
    std::fs::create_dir(&dir).unwrap();
    (root, dir)
}

#[test]
fn each_kind_of_script_gets_its_own_path_and_prints_accents() {
    let (_root, dir) = awkward();
    let scripts = [
        ("é & %OS%.ps1", format!("Write-Output \"{ACCENTS}\"\r\n[Console]::Error.WriteLine(\"err {ACCENTS}\")\r\nWrite-Output $PSCommandPath\r\nexit 3\r\n")),
        ("é & %OS%.cmd", format!("@echo off\r\necho {ACCENTS}\r\necho err {ACCENTS}>&2\r\necho \"%~f0\"\r\nexit /b 3\r\n")),
        ("é & %OS%.bat", format!("@echo off\r\necho {ACCENTS}\r\necho err {ACCENTS}>&2\r\necho \"%~f0\"\r\nexit /b 3\r\n")),
        ("é & %OS%.sh", format!("#!/bin/bash\necho '{ACCENTS}'\necho 'err {ACCENTS}' >&2\necho \"$0\"\nexit 3\n")),
    ];
    for (name, body) in scripts {
        let path = write(&dir, name, &body);
        let ran = script_run(&dir, &path, &[], &[]);
        assert_eq!(ran.code.as_deref(), Some("3"), "{name}: {}", ran.log);
        let lines: Vec<&str> = ran.log.lines().map(|l| l.trim_end().trim_matches('"')).collect();
        let own = path.to_string_lossy().into_owned();
        let own = if name.ends_with(".sh") { own.replace('\\', "/") } else { own };
        assert!(lines.contains(&ACCENTS) && lines.contains(&format!("err {ACCENTS}").as_str()), "{name}: {}", ran.log);
        assert!(lines.contains(&own.as_str()), "{name} got another path than {own}: {}", ran.log);
    }
}

#[test]
fn a_program_runs_directly_and_a_powershell_error_is_a_failure() {
    let (_root, dir) = awkward();
    let exe = dir.join("who & %OS%.exe");
    std::fs::copy(shell::system_root().join(r"System32\whoami.exe"), &exe).unwrap();
    let ran = script_run(&dir, &exe, &[], &[]);
    assert_eq!(ran.code.as_deref(), Some("0"), "{}", ran.log);
    assert!(ran.log.contains('\\'), "{}", ran.log);
    let thrown = write(&dir, "throws.ps1", "throw 'broken'\r\n");
    let ran = script_run(&dir, &thrown, &[], &[]);
    assert!(ran.code.as_deref() != Some("0") && ran.log.contains("broken"), "{:?} {}", ran.code, ran.log);
}

#[test]
fn the_log_nier_hands_over_takes_the_output_of_git_bash_after_what_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    let script = write(dir.path(), "a.sh", "echo out\necho err >&2\n");
    let log = write(dir.path(), "a.log", "before\n");
    let out = shell::open_log(&log).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_nier")).arg("script-run").arg("--end").arg(dir.path().join("a.end")).arg("--").arg(&script).stdout(out.try_clone().unwrap()).stderr(out).status().unwrap();
    assert!(status.success());
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "before\nout\nerr\n");
}

#[test]
fn a_script_that_cannot_start_still_ends_as_failed_with_the_reason() {
    let (_root, dir) = awkward();
    let odd = write(&dir, "x.txt", "no");
    let ran = script_run(&dir, &odd, &[], &[]);
    assert_eq!(ran.code.as_deref(), Some("127"));
    assert!(ran.log.contains("could not start: Nier on Windows runs .ps1"), "{}", ran.log);
    assert!(!dir.join("run.end.tmp").exists());
}

#[test]
fn a_run_as_administrator_is_elevated_and_holds_no_secret_of_the_server() {
    let (_root, dir) = awkward();
    let body = format!(
        "Write-Output \"{ACCENTS}\"\r\nWrite-Output \"secret=[$env:NIER_TEST_SECRET]\"\r\n$me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()\r\nWrite-Output \"admin=$($me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))\"\r\nexit 5\r\n"
    );
    let path = write(&dir, "root & %OS%.ps1", &body);
    let ran = script_run(&dir, &path, &["--elevate"], &[("NIER_TEST_SECRET", "not-a-real-secret")]);
    assert_eq!(ran.code.as_deref(), Some("5"), "{}", ran.log);
    assert!(ran.log.contains(ACCENTS) && ran.log.contains("secret=[]") && ran.log.contains("admin=True"), "{}", ran.log);
}

#[test]
fn the_elevated_command_holds_only_paths_and_the_prompt_is_the_default() {
    let log = std::fs::File::open(env!("CARGO_BIN_EXE_nier")).unwrap();
    let run = shell::ScriptRun { end: Path::new(r"C:\s\1.end"), script: Path::new(r"C:\a b\x.ps1"), sudo: true, pkexec: "pkexec", cwd: None, log: &log };
    let arguments = shell::runner_arguments(&run, Path::new(r"C:\a b\x.log"));
    assert_eq!(arguments, ["script-run", "--end", r"C:\s\1.end", "--log", r"C:\a b\x.log", "--elevate", "--", r"C:\a b\x.ps1"]);
    let elevated = nier::cli::win::script_run::elevation_parameters(Path::new(r"C:\a b\x.log"), Path::new(r"C:\a b\x.ps1"));
    assert_eq!(elevated, r#"script-run --elevated --log "C:\a b\x.log" -- "C:\a b\x.ps1""#);
}

#[test]
fn opening_shows_a_program_in_its_folder_and_opens_a_document() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.exe", "a.CMD", "a.ps1", "a.bat", "a.sh", "a.py", "a.vbs", "a.lnk", "a.msi", "a.reg", "a.js"] {
        assert_eq!(shell::open_action(&write(dir.path(), name, "x")).unwrap(), OpenAction::Reveal, "{name}");
    }
    for name in ["a.txt", "a.html", "a.pdf", "a.png", "a.unknown-kind"] {
        assert_eq!(shell::open_action(&write(dir.path(), name, "x")).unwrap(), OpenAction::Open, "{name}");
    }
    assert_eq!(shell::open_action(&write(dir.path(), "readme", "x")).unwrap(), OpenAction::Choose);
    assert_eq!(shell::open_action(dir.path()).unwrap(), OpenAction::Open);
}

#[tokio::test]
async fn names_windows_cannot_hold_are_refused_on_every_way_in() {
    let env = common::env().await;
    let (_, topic) = env.call("POST", "/api/topics", Some(json!({"name": "names", "kind": "task"}))).await;
    let id = topic["id"].as_i64().unwrap();
    let folder = env.topic_folder("names").await;
    for bad in ["NUL.txt", "a:b", "a.", "a ", "a?b", "com1"] {
        let refused = topic_files::save_upload(&env.state, id, bad, b"x", false).await;
        assert!(matches!(&refused, Err(ServiceError::BadRequest(m)) if m.contains("on Windows")), "{bad}: {refused:?}");
    }
    std::fs::write(folder.join("out/a.txt"), "x").unwrap();
    let areas = topic_files::areas_of(&env.state, id).await.unwrap();
    assert!(topic_files::resolve(&areas, "out/a.txt").is_ok());
    for bad in ["out/a.txt:x", "out/a.txt.", "out/a.txt ", r"out\a.txt", r"out/..\..\x", "C:/Windows/win.ini", r"C:\Windows\win.ini", "out/../a.txt"] {
        assert!(matches!(topic_files::resolve(&areas, bad), Err(ServiceError::BadRequest(_))), "{bad}");
    }
    let listed = topic_files::list_dir(&areas, "out").unwrap();
    assert_eq!(listed.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["out/a.txt"]);
    let script = nier::services::buttons::lookup("run-script").unwrap();
    for good in [r"C:\Users\x\pending\a.ps1", "C:/Users/x/pending/a.ps1"] {
        assert_eq!(nier::services::buttons::validate(script, "run", Some(&json!({"cmd": good}))), Ok(()), "{good}");
    }
    for bad in ["pending\\a.ps1", r"C:a.ps1", r"C:\x\a.ps1:stream", r"C:\x\nul\a.ps1", r"C:\x\a.ps1."] {
        assert!(nier::services::buttons::validate(script, "run", Some(&json!({"cmd": bad}))).is_err(), "{bad}");
    }
}

/// A tar with one empty file of this name, which Windows' own tar could not be given.
fn tar_of(name: &str) -> Vec<u8> {
    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[100..108].copy_from_slice(b"0000644\0");
    header[124..136].copy_from_slice(b"00000000000\0");
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].fill(b' ');
    header[156] = b'0';
    header[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    [header.as_slice(), &[0u8; 1024]].concat()
}

#[test]
fn a_bundle_holding_a_name_windows_cannot_hold_is_not_unpacked() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("bad.tar");
    std::fs::write(&bundle, tar_of("topics/1/a:b")).unwrap();
    let out = dir.path().join("out");
    let refused = topic_bundle::tar_extract(&bundle, &out);
    assert!(matches!(&refused, Err(ServiceError::BadRequest(m)) if m.contains("a:b")), "{refused:?}");
    assert!(!out.exists());
}
