#![cfg(unix)]
mod common;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

fn fake(dir: &std::path::Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/bash\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn uc_phone_10_the_push_command_runs_ssh_and_rsync_from_the_path_never_a_real_host() {
    let env = common::env().await;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = dir.path().join("calls.log");
    fake(&bin, "rsync", &format!("echo \"rsync $*\" >> {}", log.display()));
    fake(&bin, "ssh", &format!("echo \"ssh $*\" >> {}", log.display()));
    let cfg = dir.path().join("mirror.json");
    std::fs::write(&cfg, r#"{"host":"fake-homeserver","path":"/srv/nier-mirror"}"#).unwrap();
    let topics = env.state.config.topics_dir.clone();
    std::fs::create_dir_all(topics.join("1/out")).unwrap();
    let state = dir.path().join("state");
    let tmp = dir.path().join("tmp");

    let run = |extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_nier"))
            .args(["mirror", "push"])
            .args(extra)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", dir.path())
            .env("NIER_DB", &env.state.config.db_path)
            .env("NIER_TOPICS", &topics)
            .env("NIER_MIRROR_CONFIG", &cfg)
            .env("NIER_MIRROR_STATE", &state)
            .env("NIER_MIRROR_TMP", &tmp)
            .output()
            .unwrap();
        (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
    };

    let (code, out) = run(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("database sent, topics synced"), "{out}");
    let calls = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = calls.lines().collect();
    assert_eq!(lines.len(), 5, "{calls}");
    assert!(lines[0].starts_with("ssh ") && lines[0].ends_with("fake-homeserver true"), "{calls}");
    let lines = &lines[1..];
    assert!(lines[0].starts_with("ssh ") && lines[0].contains("fake-homeserver") && lines[0].contains("mkdir -p /srv/nier-mirror/topics"));
    assert!(lines[1].starts_with("rsync -a --inplace") && lines[1].contains("fake-homeserver:/srv/nier-mirror/nier.db.next"));
    assert!(lines[2].contains("mv -f /srv/nier-mirror/nier.db.next /srv/nier-mirror/nier.db"));
    assert!(lines[3].contains("--delete") && lines[3].contains("fake-homeserver:/srv/nier-mirror/topics/"));
    assert!(!tmp.join("nier.db.push").exists());

    let (code, out) = run(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("database unchanged"), "{out}");
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 7);

    let (code, out) = run(&["--force"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("database sent"), "{out}");

    fake(&bin, "ssh", "echo 'ssh: connect to host fake-homeserver port 22: No route to host' >&2; exit 255");
    let (code, out) = run(&["--force"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("does not answer, skipped"), "{out}");
}

#[tokio::test]
async fn uc_phone_10_without_mirror_json_the_command_says_so_and_exits_zero() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_nier"))
        .args(["mirror", "push"])
        .env("PATH", "/nonexistent")
        .env("HOME", dir.path())
        .env("NIER_MIRROR_CONFIG", dir.path().join("absent.json"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("nothing to do"));
}

#[tokio::test]
async fn a_broken_ssh_makes_the_command_fail_and_keep_no_state() {
    let env = common::env().await;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    fake(&bin, "rsync", "exit 0");
    fake(&bin, "ssh", "echo boom >&2; exit 255");
    let cfg = dir.path().join("mirror.json");
    std::fs::write(&cfg, r#"{"host":"fake-homeserver","path":"/srv/nier-mirror"}"#).unwrap();
    let state = dir.path().join("state");
    let out = Command::new(env!("CARGO_BIN_EXE_nier"))
        .args(["mirror", "push"])
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("HOME", dir.path())
        .env("NIER_DB", &env.state.config.db_path)
        .env("NIER_TOPICS", &env.state.config.topics_dir)
        .env("NIER_MIRROR_CONFIG", &cfg)
        .env("NIER_MIRROR_STATE", &state)
        .env("NIER_MIRROR_TMP", dir.path().join("tmp"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("boom"));
    assert!(!state.exists());
}
