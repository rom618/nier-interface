#![cfg(unix)]
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const URL_LATEST: &str = "https://github.com/rom618/nier-interface/releases/download/latest";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn script(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Out {
    code: Option<i32>,
    out: String,
    err: String,
}

struct Env {
    root: tempfile::TempDir,
    home: PathBuf,
    fakebin: PathBuf,
}

impl Env {
    fn new(build: &str) -> Option<Env> {
        if !Path::new("/usr/bin/tmux").exists() || !Path::new("/usr/bin/curl").exists() {
            eprintln!("skipped: install.sh needs /usr/bin/tmux and /usr/bin/curl");
            return None;
        }
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let fakebin = root.path().join("fakebin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(root.path().join("run")).unwrap();
        std::fs::write(home.join(".claude.json"), "{\n  \"projects\": {}\n}\n").unwrap();
        let env = Env { root, home, fakebin };
        env.fake(
            "systemctl",
            r#"d="$(dirname "$HOME")"
echo "systemctl $*" >> "$d/calls.log"
mkdir -p "$d/sysd"
for last; do :; done
case "$2" in enable|daemon-reload|restart) echo "systemctl $2 $(readlink /proc/self/fd/0)" >> "$d/stdin.log" ;; esac
case "$2" in
  is-enabled) if [ -e "$d/sysd/masked-$last" ]; then echo masked; exit 1; fi; if [ -e "$d/sysd/enabled-$last" ]; then echo enabled; exit 0; fi; echo disabled; exit 1 ;;
  is-active) [ -e "$d/sysd/active-$last" ]; exit $? ;;
  enable)
    touch "$d/sysd/enabled-$last" "$d/sysd/active-$last"
    mkdir -p "$HOME/.config/systemd/user/default.target.wants"
    ln -sfn "$(readlink -f "$HOME/.config/systemd/user/$last")" "$HOME/.config/systemd/user/default.target.wants/$last" ;;
esac
exit 0"#,
        );
        env.fake("getconf", "echo 'glibc 2.43'");
        env.fake("loginctl", "echo Linger=yes");
        env.fake("uname", "case \"$1\" in -m) echo x86_64 ;; *) echo Linux ;; esac");
        env.fake("curl", &format!("echo '{{\"ok\":true,\"build\":\"{build}\"}}'"));
        script(
            &env.home.join(".local/bin/claude"),
            r#"d="$(dirname "$HOME")"
echo "claude $*" >> "$d/calls.log"
echo "claude $1 $2 $(readlink /proc/self/fd/0)" >> "$d/stdin.log"
case "$1 $2" in
  "mcp get") if [ -e "$d/mcp-registered" ]; then printf 'nier:\n  Scope: User config\n  Type: stdio\n  Command: %s/.local/bin/nier\n  Args: mcp\n' "$HOME"; exit 0; fi; exit 1 ;;
  "mcp add") touch "$d/mcp-registered" ;;
  "mcp remove") rm -f "$d/mcp-registered" ;;
esac
exit 0"#,
        );
        Some(env)
    }

    fn fake(&self, name: &str, body: &str) {
        script(&self.fakebin.join(name), body);
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.home.join(rel)
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.path().join("calls.log")).unwrap_or_default().lines().map(String::from).collect()
    }

    fn stdin_log(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.path().join("stdin.log")).unwrap_or_default().lines().map(String::from).collect()
    }

    fn mutating_systemctl(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter_map(|l| l.strip_prefix("systemctl ").map(String::from))
            .filter(|l| !l.contains("show-environment") && !l.contains(" is-enabled ") && !l.contains(" is-active "))
            .collect()
    }

    fn tarball(&self, build: &str) -> PathBuf {
        let src = self.root.path().join(format!("src-{build}"));
        std::fs::create_dir_all(src.join("web")).unwrap();
        std::fs::create_dir_all(src.join("deploy")).unwrap();
        std::fs::create_dir_all(src.join("desktop/icons")).unwrap();
        for e in std::fs::read_dir(repo().join("deploy")).unwrap().flatten() {
            std::fs::copy(e.path(), src.join("deploy").join(e.file_name())).unwrap();
        }
        std::fs::copy(repo().join("client/deploy/nier.desktop"), src.join("desktop/nier.desktop")).unwrap();
        for s in [32, 64, 128, 256, 512] {
            std::fs::write(src.join(format!("desktop/icons/{s}.png")), format!("icon {s}")).unwrap();
        }
        std::fs::write(src.join("web/index.html"), "x").unwrap();
        std::fs::write(src.join("nier-client"), format!("client {build}")).unwrap();
        std::fs::write(src.join("BUILD"), format!("{build}\n")).unwrap();
        script(
            &src.join("nier"),
            &r#"d="$(dirname "$HOME")"
case "$1" in
  --help) echo usage; exit 0 ;;
  update) echo "nier update $(readlink /proc/self/fd/0)" >> "$d/stdin.log"; echo '{"current":"@BUILD@","latest":"@BUILD@","available":false}'; exit 0 ;;
  migrate)
    echo "nier migrate $(readlink /proc/self/fd/0)" >> "$d/stdin.log"
    echo "nier $* topics=$NIER_TOPICS scratch=$NIER_SCRATCH repos=$NIER_REPOS json=$NIER_CLAUDE_JSON db=$NIER_DB" >> "$d/calls.log"
    if [ -e "$d/claude-running" ]; then echo "TRUST refused: 1 claude process(es) running (pid 4242); quit them all, then run nier migrate trust"; exit 1; fi
    printf '{\n  "projects": {\n    "%s": {\n      "hasTrustDialogAccepted": true\n    },\n    "%s": {\n      "hasTrustDialogAccepted": true\n    },\n    "%s": {\n      "hasTrustDialogAccepted": true\n    }\n  }\n}\n' "$NIER_TOPICS" "$NIER_SCRATCH" "$NIER_REPOS" > "$NIER_CLAUDE_JSON"
    exit 0 ;;
esac
exit 2"#
                .replace("@BUILD@", build),
        );
        let out = self.root.path().join(format!("release-{build}"));
        std::fs::create_dir_all(&out).unwrap();
        let tar = out.join("nier-linux-x86_64.tar.gz");
        assert!(Command::new("tar").arg("-czf").arg(&tar).arg("-C").arg(&src).arg(".").status().unwrap().success());
        let sum = hex::encode(Sha256::digest(std::fs::read(&tar).unwrap()));
        std::fs::write(out.join("nier-linux-x86_64.tar.gz.sha256"), format!("{sum}  nier-linux-x86_64.tar.gz\n")).unwrap();
        tar
    }

    fn run(&self, args: &[&str], extra: &[(&str, &str)]) -> Out {
        self.run_script(&repo().join("install.sh"), args, extra)
    }

    fn without_system_dirs_in_unit_path(&self) -> PathBuf {
        let copy = self.root.path().join("install-private-path.sh");
        let text = std::fs::read_to_string(repo().join("install.sh")).unwrap();
        let line = "UNIT_PATH=$HOME/.local/bin:$HOME/.pi/agent/bin:/usr/local/bin:/usr/bin";
        assert!(text.contains(line));
        std::fs::write(&copy, text.replace(line, "UNIT_PATH=$HOME/.local/bin:$HOME/.pi/agent/bin")).unwrap();
        copy
    }

    fn run_script(&self, script: &Path, args: &[&str], extra: &[(&str, &str)]) -> Out {
        let path = format!("{}:/usr/bin:/bin", self.fakebin.display());
        let mut cmd = Command::new("bash");
        cmd.arg(script).args(args).current_dir(self.root.path()).env_clear().stdin(Stdio::piped());
        cmd.env("HOME", &self.home).env("PATH", path).env("USER", "tester").env("XDG_RUNTIME_DIR", self.root.path().join("run"));
        for (k, v) in extra {
            cmd.env(k, v);
        }
        let o = cmd.output().unwrap();
        Out { code: o.status.code(), out: String::from_utf8_lossy(&o.stdout).into_owned(), err: String::from_utf8_lossy(&o.stderr).into_owned() }
    }

    fn leftovers(&self) -> Vec<String> {
        std::fs::read_dir(self.root.path().join("run")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    }
}

fn fingerprint(dir: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            let md = std::fs::symlink_metadata(&p).unwrap();
            if md.file_type().is_symlink() {
                out.insert(rel, format!("link -> {}", std::fs::read_link(&p).unwrap().display()));
            } else if md.is_dir() {
                out.insert(rel, format!("dir {:o} {}.{}", md.mode(), md.mtime(), md.mtime_nsec()));
                walk(base, &p, out);
            } else {
                out.insert(rel, format!("file {:o} {}.{} {}", md.mode(), md.mtime(), md.mtime_nsec(), hex::encode(Sha256::digest(std::fs::read(&p).unwrap()))));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn link_target(p: &Path) -> String {
    std::fs::read_link(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).to_string_lossy().into_owned()
}

fn work_args<'a>(tar: &'a str) -> Vec<&'a str> {
    vec!["--yes", "--profile", "work", "--tarball", tar]
}

const WORK_ENV: [(&str, &str); 2] = [("NIER_CCFLARE_URL", "https://ccflare.test"), ("DISPLAY", ":0")];

#[test]
fn uc_install_1_a_new_machine_gets_the_release_units_env_trust_launcher_and_mcp() {
    let Some(env) = Env::new("b1b1b1b1b1b1") else { return };
    let tar = env.tarball("b1b1b1b1b1b1");
    let tar = tar.to_str().unwrap();
    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("release: b1b1b1b1b1b1") && o.out.contains("profile: work (from --profile)   updates: latest (default)") && o.out.trim_end().ends_with("done"), "{}", o.out);

    let lib = env.path(".local/lib/nier");
    assert_eq!(link_target(&lib.join("current")), "releases/b1b1b1b1b1b1");
    assert!(lib.join("releases/b1b1b1b1b1b1/nier").is_file() && lib.join("releases/b1b1b1b1b1b1/web/index.html").is_file());
    assert_eq!(std::fs::read_to_string(lib.join("nier-client")).unwrap(), "client b1b1b1b1b1b1");
    assert_eq!(std::fs::metadata(lib.join("nier-client")).unwrap().permissions().mode() & 0o777, 0o755);
    assert!(!lib.join("releases/b1b1b1b1b1b1.tmp").exists() && !lib.join("current.new").exists());
    assert_eq!(link_target(&env.path(".local/bin/nier")), lib.join("current/nier").to_string_lossy());
    assert_eq!(link_target(&env.path(".local/bin/nier-client")), lib.join("nier-client").to_string_lossy());

    let envfile = env.path(".config/nier/nier.env");
    assert_eq!(
        std::fs::read_to_string(&envfile).unwrap(),
        format!("NIER_USAGE=ccflare\nNIER_CCFLARE_URL=https://ccflare.test\nNIER_CCFLARE_KEY_COMMAND=concierge key claude-code\nNIER_PERMISSION_JUDGE=external\nNIER_LAPOSTE=on\nNIER_UPDATE_URL={URL_LATEST}\n")
    );
    assert_eq!(std::fs::metadata(&envfile).unwrap().permissions().mode() & 0o777, 0o600);

    for u in ["nier.service", "nier-tmux.service", "nier-health.service", "nier-health.timer", "nier-update.service"] {
        assert_eq!(link_target(&env.path(&format!(".config/systemd/user/{u}"))), lib.join("current/deploy").join(u).to_string_lossy(), "{u}");
    }
    assert!(!env.path(".config/systemd/user/nier-mirror-push.timer").exists());
    assert_eq!(
        env.mutating_systemctl(),
        vec!["--user daemon-reload", "--user enable --now nier-tmux.service", "--user enable --now nier.service", "--user enable --now nier-health.timer"]
    );

    let trust = env.calls().into_iter().find(|l| l.starts_with("nier migrate trust")).expect("trust was not run");
    let home = env.home.display();
    assert!(trust.contains(&format!("topics={home}/.local/share/nier/topics scratch={home}/.cache/nier/topics repos={home}/.cache/nier/repos json={home}/.claude.json")), "{trust}");
    assert!(!trust.contains(&format!("db={home}/.local")), "the trust command must not open the real database: {trust}");
    assert!(std::fs::read_to_string(env.path(".claude.json")).unwrap().contains("hasTrustDialogAccepted"));
    assert!(env.calls().contains(&format!("claude mcp add -s user nier -- {home}/.local/bin/nier mcp")));

    let launcher = std::fs::read_to_string(env.path(".local/share/applications/nier-client.desktop")).unwrap();
    assert!(launcher.contains(&format!("Exec={home}/.local/bin/nier-client")) && launcher.contains("Icon=nier"), "{launcher}");
    for s in [32, 64, 128, 256, 512] {
        assert_eq!(link_target(&env.path(&format!(".local/share/icons/hicolor/{s}x{s}/apps/nier.png"))), lib.join(format!("current/desktop/icons/{s}.png")).to_string_lossy());
    }
    assert!(env.leftovers().is_empty(), "{:?}", env.leftovers());
}

#[test]
fn uc_install_10_enable_links_in_wants_directories_point_at_the_unit_in_the_user_directory() {
    let Some(env) = Env::new("c1c1c1c1c1c1") else { return };
    let tar = env.tarball("c1c1c1c1c1c1");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&work_args(tar), &WORK_ENV).code, Some(0));
    let units = env.path(".config/systemd/user");
    for u in ["nier.service", "nier-tmux.service", "nier-health.timer"] {
        assert_eq!(link_target(&units.join("default.target.wants").join(u)), units.join(u).to_string_lossy(), "{u}");
    }

    let wants = units.join("default.target.wants/nier.service");
    std::fs::remove_file(&wants).unwrap();
    std::os::unix::fs::symlink(env.path(".local/lib/nier/releases/gone/deploy/nier.service"), &wants).unwrap();
    let o = env.run(&["--yes"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(link_target(&wants), units.join("nier.service").to_string_lossy());
}

#[test]
fn uc_install_11_children_never_read_the_script_stdin() {
    let Some(env) = Env::new("c2c2c2c2c2c2") else { return };
    let tar = env.tarball("c2c2c2c2c2c2");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&work_args(tar), &WORK_ENV).code, Some(0));
    assert_eq!(env.run(&["--yes"], &WORK_ENV).code, Some(0));
    let log = env.stdin_log();
    for what in ["claude mcp add", "nier migrate", "nier update", "systemctl enable", "systemctl daemon-reload"] {
        assert!(log.iter().any(|l| l.starts_with(what)), "{what} not seen: {log:?}");
    }
    let bad: Vec<&String> = log.iter().filter(|l| !l.ends_with("/dev/null")).collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn uc_install_12_a_truncated_download_runs_nothing() {
    let Some(env) = Env::new("c3c3c3c3c3c3") else { return };
    let tar = env.tarball("c3c3c3c3c3c3");
    let tar = tar.to_str().unwrap();
    let text = std::fs::read_to_string(repo().join("install.sh")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.last(), Some(&"main \"$@\""));
    let before = fingerprint(&env.home);
    let mut cuts: Vec<usize> = (10..lines.len()).step_by(20).collect();
    cuts.push(lines.len() - 1);
    for n in cuts {
        let part = env.root.path().join("partial.sh");
        std::fs::write(&part, lines[..n].join("\n")).unwrap();
        let o = env.run_script(&part, &["--dry-run", "--yes", "--profile", "work", "--tarball", tar], &WORK_ENV);
        assert!(o.out.is_empty(), "first {n} lines printed: {}", o.out);
        assert!(env.calls().is_empty(), "first {n} lines ran: {:?}", env.calls());
        assert_eq!(fingerprint(&env.home), before, "first {n} lines");
    }
}

fn backed_up(env: &Env, suffix: &str) -> Vec<String> {
    let base = env.path(".local/state/nier/install-backup");
    if !base.exists() {
        return Vec::new();
    }
    fingerprint(&base).into_iter().filter(|(k, v)| k.ends_with(suffix) && v.starts_with("file")).map(|(k, _)| std::fs::read_to_string(base.join(k)).unwrap()).collect()
}

#[test]
fn uc_install_13_a_launcher_or_icon_that_is_not_ours_is_saved_before_it_is_replaced_and_removal_only_takes_ours() {
    let Some(env) = Env::new("c4c4c4c4c4c4") else { return };
    let tar = env.tarball("c4c4c4c4c4c4");
    let tar = tar.to_str().unwrap();
    let launcher = env.path(".local/share/applications/nier-client.desktop");
    let icon = env.path(".local/share/icons/hicolor/32x32/apps/nier.png");
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::create_dir_all(icon.parent().unwrap()).unwrap();
    std::fs::write(&launcher, "[Desktop Entry]\nName=Mine\n").unwrap();
    std::fs::write(&icon, "my icon").unwrap();

    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(backed_up(&env, "nier-client.desktop"), vec!["[Desktop Entry]\nName=Mine\n"]);
    assert_eq!(backed_up(&env, "32x32/apps/nier.png"), vec!["my icon"]);
    assert!(std::fs::read_to_string(&launcher).unwrap().contains("X-Nier-Installer=1"));
    assert!(icon.is_symlink());

    let o = env.run(&["--yes", "--no-desktop"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!launcher.exists() && !icon.exists());
    assert!(backed_up(&env, "nier-client.desktop").iter().any(|c| c.contains("X-Nier-Installer=1")));

    std::fs::write(&launcher, "[Desktop Entry]\nName=Other\n").unwrap();
    let o = env.run(&["--yes", "--no-desktop"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(std::fs::read_to_string(&launcher).unwrap(), "[Desktop Entry]\nName=Other\n");
    assert!(o.out.contains("note: ") && o.out.contains("is not the launcher Nier installed: left as is"), "{}", o.out);
}

#[test]
fn uc_install_2_a_second_run_writes_nothing_and_calls_nothing_that_changes() {
    let Some(env) = Env::new("b2b2b2b2b2b2") else { return };
    let tar = env.tarball("b2b2b2b2b2b2");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&work_args(tar), &WORK_ENV).code, Some(0));
    let calls = env.calls().len();
    let before = fingerprint(&env.home);

    let o = env.run(&["--yes"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(o.out.contains("installed: release b2b2b2b2b2b2") && o.out.contains("profile: work (from NIER_USAGE)   updates: latest (from NIER_UPDATE_URL)"), "{}", o.out);
    for word in ["link ", "write ", "run ", "install "] {
        assert!(!o.out.lines().any(|l| l.starts_with(word)), "{word}: {}", o.out);
    }
    let after: Vec<String> = env.calls().split_off(calls);
    assert!(after.iter().all(|l| !l.starts_with("nier migrate") && !l.starts_with("claude mcp add") && !l.contains("daemon-reload") && !l.contains(" enable ") && !l.contains("restart")), "{after:?}");
    assert!(!env.path(".local/state/nier").exists());
}

#[test]
fn uc_install_3_dry_run_asks_and_checks_but_writes_nothing() {
    let Some(env) = Env::new("b3b3b3b3b3b3") else { return };
    let tar = env.tarball("b3b3b3b3b3b3");
    let tar = tar.to_str().unwrap();
    let before = fingerprint(&env.home);
    let o = env.run(&["--dry-run", "--yes", "--profile", "work", "--tarball", tar], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(o.out.contains("release: b3b3b3b3b3b3") && o.out.contains("would: install release b3b3b3b3b3b3") && o.out.contains("would: link ") && o.out.contains("would: run nier migrate trust"), "{}", o.out);
    assert!(o.out.trim_end().ends_with("dry run, nothing changed"), "{}", o.out);
    assert!(env.mutating_systemctl().is_empty(), "{:?}", env.mutating_systemctl());
    assert!(!env.calls().iter().any(|l| l.starts_with("claude mcp add") || l.starts_with("nier migrate")));
    assert!(env.leftovers().is_empty(), "{:?}", env.leftovers());

    let refused = env.run(&["--profile", "work", "--tarball", tar], &WORK_ENV);
    assert_eq!(refused.code, Some(1));
    assert!(refused.err.contains("stdin is not a terminal") && refused.err.contains("--yes"), "{}", refused.err);
}

#[test]
fn uc_install_4_units_copies_and_broken_links_become_links_and_a_different_copy_is_saved() {
    let Some(env) = Env::new("b4b4b4b4b4b4") else { return };
    let tar = env.tarball("b4b4b4b4b4b4");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&work_args(tar), &WORK_ENV).code, Some(0));
    let units = env.path(".config/systemd/user");
    let deploy = env.path(".local/lib/nier/current/deploy");
    std::fs::remove_file(units.join("nier.service")).unwrap();
    std::fs::copy(deploy.join("nier.service"), units.join("nier.service")).unwrap();
    std::fs::remove_file(units.join("nier-tmux.service")).unwrap();
    std::fs::write(units.join("nier-tmux.service"), "[Service]\n# local change\n").unwrap();
    std::fs::remove_file(units.join("nier-health.service")).unwrap();
    std::os::unix::fs::symlink(env.path(".local/lib/nier/releases/gone/deploy/nier-health.service"), units.join("nier-health.service")).unwrap();
    std::fs::remove_file(units.join("nier-update.service")).unwrap();
    std::fs::write(units.join("nier-sauvegarde.service"), "[Service]\n").unwrap();
    let applied = env.mutating_systemctl().len();

    let o = env.run(&["--yes"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    for u in ["nier.service", "nier-tmux.service", "nier-health.service", "nier-update.service"] {
        assert_eq!(link_target(&units.join(u)), deploy.join(u).to_string_lossy(), "{u}");
    }
    assert!(o.out.contains("nier.service") && o.out.contains("(replaces an identical copy)") && o.out.contains("(was a broken link to releases/gone/deploy/nier-health.service)"), "{}", o.out);
    assert!(o.out.contains("note: your previous nier-tmux.service is in ") && o.out.contains("systemctl --user edit nier-tmux"), "{}", o.out);
    let backups: Vec<String> = fingerprint(&env.path(".local/state/nier/install-backup")).into_keys().filter(|k| k.contains("nier")).collect();
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert!(backups[0].ends_with(".config/systemd/user/nier-tmux.service"), "{backups:?}");
    let saved = env.path(&format!(".local/state/nier/install-backup/{}", backups[0]));
    assert_eq!(std::fs::read_to_string(saved).unwrap(), "[Service]\n# local change\n");
    assert_eq!(std::fs::read_to_string(units.join("nier-sauvegarde.service")).unwrap(), "[Service]\n");
    assert_eq!(env.mutating_systemctl().split_off(applied), vec!["--user daemon-reload"]);
}

#[test]
fn uc_install_5_nier_env_gains_the_update_url_keeps_the_rest_never_re_adds_fixed_keys_and_changes_a_key_only_when_given() {
    let Some(env) = Env::new("b5b5b5b5b5b5") else { return };
    let tar = env.tarball("b5b5b5b5b5b5");
    let tar = tar.to_str().unwrap();
    let original = "RUST_LOG=debug\n# kept\nNIER_CCFLARE_URL=https://old.test\nNIER_USAGE=ccflare";
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, original).unwrap();
    std::fs::set_permissions(&envfile, std::fs::Permissions::from_mode(0o600)).unwrap();

    let o = env.run(&work_args(tar), &[("NIER_CCFLARE_URL", "https://new.test"), ("DISPLAY", ":0")]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(
        std::fs::read_to_string(&envfile).unwrap(),
        format!("RUST_LOG=debug\n# kept\nNIER_CCFLARE_URL=https://old.test\nNIER_USAGE=ccflare\nNIER_UPDATE_URL={URL_LATEST}\n")
    );
    assert_eq!(std::fs::metadata(&envfile).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(o.out.contains("note: NIER_CCFLARE_URL in the environment differs from ~/.config/nier/nier.env: kept the file's value") && o.out.contains("nier.env: add NIER_UPDATE_URL") && !o.out.contains("NIER_LAPOSTE"), "{}", o.out);
    assert!(!o.out.contains("https://new.test") && !o.out.contains("https://old.test"), "values must not be printed: {}", o.out);
    let backup = fingerprint(&env.path(".local/state/nier/install-backup")).into_keys().find(|k| k.ends_with(".config/nier/nier.env")).expect("no backup of nier.env");
    assert_eq!(std::fs::read_to_string(env.path(&format!(".local/state/nier/install-backup/{backup}"))).unwrap(), original);

    let kept = std::fs::read_to_string(&envfile).unwrap();
    let again = env.run(&["--yes"], &[("DISPLAY", ":0")]);
    assert_eq!(again.code, Some(0), "{}{}", again.out, again.err);
    assert_eq!(std::fs::read_to_string(&envfile).unwrap(), kept);
}

#[test]
fn uc_install_14_a_variable_fills_a_missing_key_and_never_replaces_a_value_nier_env_has() {
    let Some(env) = Env::new("c5c5c5c5c5c5") else { return };
    let tar = env.tarball("c5c5c5c5c5c5");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&work_args(tar), &WORK_ENV).code, Some(0));
    let envfile = env.path(".config/nier/nier.env");
    let kept = std::fs::read_to_string(&envfile).unwrap();

    let o = env.run(&["--yes"], &[("NIER_UPDATE_URL", "https://other.test/x"), ("NIER_CCFLARE_URL", "https://ccflare.test"), ("DISPLAY", ":0")]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(std::fs::read_to_string(&envfile).unwrap(), kept);
    assert!(o.out.contains("note: NIER_UPDATE_URL in the environment differs") && !o.out.contains("NIER_CCFLARE_URL in the environment"), "{}", o.out);

    let o = env.run(&["--yes", "--channel", "stable"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(std::fs::read_to_string(&envfile).unwrap().contains("NIER_UPDATE_URL=https://github.com/rom618/nier-interface/releases/latest/download\n"));
}

#[test]
fn uc_install_15_a_unit_the_user_disabled_or_masked_is_not_enabled_again() {
    let Some(env) = Env::new("c6c6c6c6c6c6") else { return };
    let tar = env.tarball("c6c6c6c6c6c6");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&work_args(tar), &WORK_ENV).code, Some(0));
    let sysd = env.root.path().join("sysd");
    let units = env.path(".config/systemd/user");
    std::fs::remove_file(sysd.join("enabled-nier-health.timer")).unwrap();
    std::fs::remove_file(units.join("nier-tmux.service")).unwrap();
    std::os::unix::fs::symlink("/dev/null", units.join("nier-tmux.service")).unwrap();
    std::fs::write(sysd.join("masked-nier.service"), "").unwrap();
    let applied = env.mutating_systemctl().len();

    let o = env.run(&["--yes"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(env.mutating_systemctl().split_off(applied), Vec::<String>::new());
    assert_eq!(link_target(&units.join("nier-tmux.service")), "/dev/null");
    assert!(o.out.contains("note: nier-health.timer is not enabled: left as is") && o.out.contains("note: nier-tmux.service is masked: left as is") && o.out.contains("note: nier.service is masked: left as is"), "{}", o.out);
}

#[test]
fn uc_install_16_a_service_that_was_stopped_is_not_started_and_the_health_check_is_skipped() {
    let Some(env) = Env::new("c7c7c7c7c7c7") else { return };
    let tar = env.tarball("c7c7c7c7c7c7");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&work_args(tar), &WORK_ENV).code, Some(0));
    std::fs::remove_file(env.root.path().join("sysd/active-nier.service")).unwrap();
    env.fake("curl", "exit 7");
    let applied = env.mutating_systemctl().len();

    let o = env.run(&["--yes"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("note: nier.service was not running before this run and was not started: health check skipped"), "{}", o.out);
    assert_eq!(env.mutating_systemctl().split_off(applied), Vec::<String>::new());
}

#[test]
fn uc_install_6_a_missing_vital_prerequisite_stops_with_the_fix_and_writes_nothing() {
    let Some(env) = Env::new("b6b6b6b6b6b6") else { return };
    let tar = env.tarball("b6b6b6b6b6b6");
    let tar = tar.to_str().unwrap();
    let before = fingerprint(&env.home);

    let private = env.without_system_dirs_in_unit_path();
    std::fs::rename(env.path(".local/bin/claude"), env.root.path().join("claude-moved")).unwrap();
    let o = env.run_script(&private, &work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("claude not found in the PATH of the Nier unit") && o.err.contains("install Claude Code"), "{}", o.err);

    std::fs::copy(env.root.path().join("claude-moved"), env.fakebin.join("claude")).unwrap();
    let o = env.run_script(&private, &work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(1));
    assert!(o.err.contains("outside the PATH of the Nier unit") && o.err.contains("fakebin/claude"), "{}", o.err);
    std::fs::remove_file(env.fakebin.join("claude")).unwrap();
    std::fs::copy(env.root.path().join("claude-moved"), env.path(".local/bin/claude")).unwrap();
    std::fs::set_permissions(env.path(".local/bin/claude"), std::fs::Permissions::from_mode(0o755)).unwrap();

    std::fs::remove_file(env.path(".claude.json")).unwrap();
    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(1));
    assert!(o.err.contains("run claude once and sign in"), "{}", o.err);
    std::fs::write(env.path(".claude.json"), "{\n  \"projects\": {}\n}\n").unwrap();

    env.fake("getconf", "echo 'glibc 2.31'");
    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(1));
    assert!(o.err.contains("glibc 2.39 or newer") && o.err.contains("2.31"), "{}", o.err);
    env.fake("getconf", "echo 'glibc 2.43'");

    env.fake("systemctl", "[ \"$2\" = show-environment ] && exit 1\nexit 0");
    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(1));
    assert!(o.err.contains("no user systemd session"), "{}", o.err);

    let after = fingerprint(&env.home);
    assert_eq!(after.keys().filter(|k| !before.contains_key(*k)).cloned().collect::<Vec<_>>(), Vec::<String>::new());
    assert!(!env.path(".local/lib/nier").exists() && !env.path(".config").exists());
    assert!(env.leftovers().is_empty());
}

#[test]
fn uc_install_7_a_source_build_is_not_switched_without_the_flag() {
    let Some(env) = Env::new("b7b7b7b7b7b7") else { return };
    let tar = env.tarball("b7b7b7b7b7b7");
    let tar = tar.to_str().unwrap();
    let built = env.root.path().join("checkout/target/release/nier");
    script(&built, "exit 0");
    std::fs::create_dir_all(env.path(".local/bin")).unwrap();
    std::os::unix::fs::symlink(&built, env.path(".local/bin/nier")).unwrap();
    let before = fingerprint(&env.home);

    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("a source build") && o.err.contains("--switch-from-source") && o.err.contains("nothing changed"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(env.mutating_systemctl().is_empty());

    let mut args = work_args(tar);
    args.push("--switch-from-source");
    let o = env.run(&args, &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(link_target(&env.path(".local/bin/nier")), env.path(".local/lib/nier/current/nier").to_string_lossy());
    assert!(built.is_file());
}

#[test]
fn uc_install_8_a_wrong_sha256_stops_before_anything_is_written() {
    let Some(env) = Env::new("b8b8b8b8b8b8") else { return };
    let tar = env.tarball("b8b8b8b8b8b8");
    std::fs::write(format!("{}.sha256", tar.display()), format!("{}  nier-linux-x86_64.tar.gz\n", "0".repeat(64))).unwrap();
    let before = fingerprint(&env.home);
    let o = env.run(&work_args(tar.to_str().unwrap()), &WORK_ENV);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("sha256 mismatch") && o.err.contains("nothing was written"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(env.mutating_systemctl().is_empty());
    assert!(env.leftovers().is_empty(), "{:?}", env.leftovers());
}

#[test]
fn uc_install_9_a_running_claude_leaves_trust_for_later_and_the_next_run_adds_it() {
    let Some(env) = Env::new("b9b9b9b9b9b9") else { return };
    let tar = env.tarball("b9b9b9b9b9b9");
    let tar = tar.to_str().unwrap();
    std::fs::write(env.root.path().join("claude-running"), "").unwrap();

    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("TRUST refused") && o.out.contains("note: folders not trusted yet: quit every claude process, then run nier migrate trust"), "{}", o.out);
    assert_eq!(std::fs::read_to_string(env.path(".claude.json")).unwrap(), "{\n  \"projects\": {}\n}\n");
    assert!(env.path(".local/lib/nier/current/nier").is_file() && env.path(".config/systemd/user/nier.service").is_symlink());

    std::fs::remove_file(env.root.path().join("claude-running")).unwrap();
    let o = env.run(&["--yes"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(!o.out.contains("TRUST refused") && !o.out.contains("not trusted yet"), "{}", o.out);
    assert!(std::fs::read_to_string(env.path(".claude.json")).unwrap().matches("hasTrustDialogAccepted\": true").count() == 3);

    let o = env.run(&["status"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("installed: release b9b9b9b9b9b9") && o.out.contains("unit nier.service: linked") && o.out.contains("mcp nier: registered") && o.out.contains("icons 5/5"), "{}", o.out);
    assert!(o.out.contains("trust ~/.local/share/nier/topics: yes") && o.out.contains("trust ~/.cache/nier/repos: yes") && o.out.contains("nier.env: NIER_USAGE NIER_CCFLARE_URL"), "{}", o.out);
}

#[test]
fn uc_install_9_a_trusted_parent_covers_the_folders_and_trust_is_not_run() {
    let Some(env) = Env::new("b8b8b8b8b8b8") else { return };
    let tar = env.tarball("b8b8b8b8b8b8");
    let tar = tar.to_str().unwrap();
    let home = env.home.display();
    let text = format!("{{\n  \"projects\": {{\n    \"{home}\": {{\n      \"hasTrustDialogAccepted\": true\n    }}\n  }}\n}}\n");
    std::fs::write(env.path(".claude.json"), &text).unwrap();

    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(env.calls().iter().all(|l| !l.starts_with("nier migrate trust")), "{:?}", env.calls());
    assert_eq!(std::fs::read_to_string(env.path(".claude.json")).unwrap(), text);

    let o = env.run(&["status"], &[]);
    assert!(o.out.contains("trust ~/.local/share/nier/topics: yes") && o.out.contains("trust ~/.cache/nier/repos: yes"), "{}", o.out);
}

#[test]
fn uc_install_9_a_relative_or_tilde_folder_in_nier_env_does_not_hang_the_trust_check() {
    let Some(env) = Env::new("b7b7b7b7b7b7") else { return };
    let tar = env.tarball("b7b7b7b7b7b7");
    let tar = tar.to_str().unwrap();
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    std::fs::write(env.path(".config/nier/nier.env"), "NIER_TOPICS=~/topics\nNIER_REPOS=repos\n").unwrap();

    let o = env.run(&work_args(tar), &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    let o = env.run(&["status"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
}

#[test]
fn uc_install_17_status_compares_with_the_channel_this_machine_follows() {
    let Some(env) = Env::new("c1c1c1c1c1c1") else { return };
    let tar = env.tarball("c1c1c1c1c1c1");
    let tar = tar.to_str().unwrap();
    assert_eq!(env.run(&work_args(tar), &WORK_ENV).code, Some(0));
    let nier = env.path(".local/lib/nier/releases/c1c1c1c1c1c1/nier");
    script(
        &nier,
        r#"case "$NIER_UPDATE_URL" in
  */releases/latest/download) echo '{"current":"c1c1c1c1c1c1","latest":"d2d2d2d2d2d2","available":true}' ;;
  */releases/download/latest) echo '{"current":"c1c1c1c1c1c1","latest":"c1c1c1c1c1c1","available":false}' ;;
esac"#,
    );
    let o = env.run(&["status"], &[]);
    assert!(o.out.contains("installed: release c1c1c1c1c1c1 (latest: c1c1c1c1c1c1)"), "{}", o.out);
    let envfile = env.path(".config/nier/nier.env");
    let text = std::fs::read_to_string(&envfile).unwrap().replace("releases/download/latest", "releases/latest/download");
    std::fs::write(&envfile, text).unwrap();
    let o = env.run(&["status"], &[]);
    assert!(o.out.contains("installed: release c1c1c1c1c1c1 (stable: d2d2d2d2d2d2)"), "{}", o.out);
}

fn env_line(envfile: &Path, key: &str) -> Option<String> {
    std::fs::read_to_string(envfile).unwrap().lines().find_map(|l| l.strip_prefix(&format!("{key}=")).map(String::from))
}

#[test]
fn uc_install_18_without_a_usage_address_usage_is_off_and_giving_it_later_turns_it_on() {
    for (build, profile, url_key, kind) in [("d1d1d1d1d1d1", "personal", "NIER_AETHER_URL", "aether"), ("d2d2d2d2d2d2", "work", "NIER_CCFLARE_URL", "ccflare")] {
        let Some(env) = Env::new(build) else { return };
        let tar = env.tarball(build);
        let o = env.run(&["--yes", "--profile", profile, "--tarball", tar.to_str().unwrap()], &[]);
        assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
        let envfile = env.path(".config/nier/nier.env");
        assert_eq!(env_line(&envfile, "NIER_USAGE").as_deref(), Some(""));
        assert_eq!(env_line(&envfile, url_key), None);
        assert!(o.out.contains(&format!("note: no {url_key}: no usage meter")), "{}", o.out);

        let before = fingerprint(&env.home);
        let o = env.run(&["--yes"], &[]);
        assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
        assert!(o.out.contains(&format!("profile: {profile} (from nier.env)")), "{}", o.out);
        assert_eq!(fingerprint(&env.home), before);

        let o = env.run(&["--yes"], &[(url_key, "https://usage.test")]);
        assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
        assert_eq!(env_line(&envfile, "NIER_USAGE").as_deref(), Some(kind));
        assert_eq!(env_line(&envfile, url_key).as_deref(), Some("https://usage.test"));
        assert!(!o.out.contains("no usage meter, Nier runs"), "{}", o.out);
    }
}

#[test]
fn uc_install_18_a_nier_env_that_names_the_service_without_its_address_is_repaired() {
    let Some(env) = Env::new("d3d3d3d3d3d3") else { return };
    let tar = env.tarball("d3d3d3d3d3d3");
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, "# kept\nNIER_USAGE=aether\nNIER_PERMISSION_JUDGE=nier\n").unwrap();
    let o = env.run(&["--yes", "--tarball", tar.to_str().unwrap()], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(std::fs::read_to_string(&envfile).unwrap().starts_with("# kept\nNIER_USAGE=\nNIER_PERMISSION_JUDGE=nier\n"));
    assert!(o.out.contains("note: changed NIER_USAGE"), "{}", o.out);
}

#[test]
fn an_empty_update_url_is_kept() {
    let Some(env) = Env::new("e1e1e1e1e1e1") else { return };
    let tar = env.tarball("e1e1e1e1e1e1");
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, "NIER_UPDATE_URL=\n").unwrap();

    let o = env.run(&work_args(tar.to_str().unwrap()), &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(env_line(&envfile, "NIER_UPDATE_URL").as_deref(), Some(""));
    assert!(o.out.contains("updates: off (from nier.env)"), "{}", o.out);

    let before = fingerprint(&env.home);
    let o = env.run(&["--yes"], &[("NIER_UPDATE_URL", "https://other.test/x"), ("DISPLAY", ":0")]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(o.out.contains("installed: release e1e1e1e1e1e1") && o.out.contains("updates: off (from nier.env)"), "{}", o.out);

    let o = env.run(&["status"], &[]);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert!(o.out.contains("installed: release e1e1e1e1e1e1 (off: unknown)"), "{}", o.out);
    assert!(!env.stdin_log().iter().any(|l| l.starts_with("nier update")), "{:?}", env.stdin_log());
}

#[test]
fn an_empty_update_url_needs_a_tarball() {
    let Some(env) = Env::new("e2e2e2e2e2e2") else { return };
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    std::fs::write(env.path(".config/nier/nier.env"), "NIER_UPDATE_URL=\n").unwrap();
    let before = fingerprint(&env.home);

    let o = env.run(&["--yes", "--profile", "work"], &WORK_ENV);
    assert_eq!(o.code, Some(1), "{}{}", o.out, o.err);
    assert!(o.err.contains("updates are off in nier.env: give --tarball or --channel"), "{}", o.err);
    assert_eq!(fingerprint(&env.home), before);
    assert!(env.mutating_systemctl().is_empty());
}

#[test]
fn channel_turns_updates_back_on() {
    let Some(env) = Env::new("e3e3e3e3e3e3") else { return };
    let tar = env.tarball("e3e3e3e3e3e3");
    std::fs::create_dir_all(env.path(".config/nier")).unwrap();
    let envfile = env.path(".config/nier/nier.env");
    std::fs::write(&envfile, "NIER_UPDATE_URL=\n").unwrap();
    assert_eq!(env.run(&work_args(tar.to_str().unwrap()), &WORK_ENV).code, Some(0));
    assert_eq!(env_line(&envfile, "NIER_UPDATE_URL").as_deref(), Some(""));

    let o = env.run(&["--yes", "--channel", "stable"], &WORK_ENV);
    assert_eq!(o.code, Some(0), "{}{}", o.out, o.err);
    assert_eq!(env_line(&envfile, "NIER_UPDATE_URL").as_deref(), Some("https://github.com/rom618/nier-interface/releases/latest/download"));
    assert!(o.out.contains("updates: stable (from --channel)"), "{}", o.out);
}
