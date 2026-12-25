mod common;
use nier::services::low_disk::{self, Limits, LowDiskReport, Memory, Mode};
use nier::services::scratch_sweep;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";
const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;

/// Windows keeps every folder while any cargo runs: the tests that start one run alone.
static CARGO: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

struct Env<T> {
    env: common::Env,
    _turn: T,
}

impl<T> std::ops::Deref for Env<T> {
    type Target = common::Env;

    fn deref(&self) -> &common::Env {
        &self.env
    }
}

async fn env() -> Env<tokio::sync::RwLockReadGuard<'static, ()>> {
    let turn = CARGO.read().await;
    Env { env: common::env().await, _turn: turn }
}

async fn env_alone() -> Env<tokio::sync::RwLockWriteGuard<'static, ()>> {
    let turn = CARGO.write().await;
    Env { env: common::env().await, _turn: turn }
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn sleeper() -> Command {
    let (program, args): (&str, &[&str]) = if cfg!(windows) { ("ping", &["-n", "60", "127.0.0.1"]) } else { ("sleep", &["60"]) };
    let mut command = Command::new(program);
    command.args(args).stdout(Stdio::null());
    command
}

fn sleep_in(dir: &Path) -> Running {
    Running(sleeper().current_dir(dir).spawn().unwrap())
}

const SLEEPER: &str = if cfg!(windows) { "PING" } else { "sleep" };

fn user_of(running: &Running) -> String {
    format!("{SLEEPER} pid {}", running.0.id())
}

fn working_in(running: &Running) -> String {
    format!("in use: {} ({})", user_of(running), if cfg!(windows) { "open file" } else { "cwd" })
}

fn age(path: &Path, secs: u64) {
    let t = SystemTime::now() - Duration::from_secs(secs);
    nier::platform::files::set_dir_mtime(path, t).unwrap();
}

fn target(env: &common::Env, topic: i64, name: &str, secs: u64) -> PathBuf {
    let t = env.state.config.scratch_dir.join(topic.to_string()).join("work").join(name);
    std::fs::create_dir_all(t.join("debug")).unwrap();
    std::fs::write(t.join("CACHEDIR.TAG"), TAG).unwrap();
    std::fs::write(t.join("debug/big.bin"), vec![1u8; 4096]).unwrap();
    for p in [t.join("debug/big.bin"), t.join("debug"), t.join("CACHEDIR.TAG"), t.clone()] {
        age(&p, secs);
    }
    t
}

fn size(t: &Path) -> u64 {
    let on_disk = |p: &PathBuf| {
        let meta = p.metadata().unwrap();
        nier::platform::files::allocated(p, &meta).0
    };
    [t.join("CACHEDIR.TAG"), t.join("debug/big.bin")].iter().map(on_disk).sum()
}

fn limits(stop: u64) -> Limits {
    Limits { start: 1 << 40, stop, urgent: 0, topic_max: u64::MAX, min_idle: Duration::from_secs(HOUR), live_recent: Duration::from_secs(6 * HOUR) }
}

async fn run(env: &common::Env, mode: Mode, limits: &Limits, dry_run: bool, live: &[i64]) -> LowDiskReport {
    env.disk.set_path(&env.state.config.scratch_dir, 1, 0);
    let live: BTreeSet<i64> = live.iter().copied().collect();
    let mut memory = Memory::new(Instant::now());
    low_disk::pass_with(&env.state, mode, limits, dry_run, &mut memory, || std::future::ready(Ok(live.clone())), Path::new("/proc")).await.unwrap()
}

fn removed(r: &LowDiskReport) -> Vec<String> {
    r.entries.iter().map(|e| Path::new(&e.path).file_name().unwrap().to_string_lossy().into_owned()).collect()
}

fn reason(r: &LowDiskReport, dir: &Path) -> String {
    r.skipped.iter().find(|s| Path::new(&s.path) == dir).map(|s| s.reason.clone()).unwrap_or_default()
}

#[tokio::test]
async fn low_mode_removes_the_oldest_folders_until_the_stop_level() {
    let env = env().await;
    let made: Vec<PathBuf> = [("d1", 1), ("d2", 2), ("d3", 3), ("d4", 4)].iter().map(|(n, d)| target(&env, 5, n, d * DAY)).collect();
    let r = run(&env, Mode::Low, &limits(2 * size(&made[0])), false, &[]).await;
    assert_eq!((removed(&r), r.not_needed, r.errors), (vec!["d4".to_string(), "d3".to_string()], 2, 0), "{r:?}");
    assert!(made[0].exists() && made[1].exists() && !made[2].exists() && !made[3].exists());
    assert_eq!(r.freed, 4 * size(&made[0]) / 2);
    assert!(r.entries.iter().all(|e| e.status == scratch_sweep::STATUS_REMOVED));
}

#[tokio::test]
async fn low_mode_does_nothing_above_the_start_level() {
    let env = env().await;
    let old = target(&env, 5, "old", 30 * DAY);
    let bounds = Limits { start: 0, ..limits(u64::MAX) };
    let r = run(&env, Mode::Low, &bounds, false, &[]).await;
    assert_eq!((r.removed, r.not_needed), (0, 1), "{r:?}");
    assert!(old.exists());
}

#[tokio::test]
async fn a_folder_a_process_uses_is_kept_and_the_next_oldest_goes() {
    let env = env().await;
    let held = target(&env, 5, "held", 9 * DAY);
    let next = target(&env, 5, "next", 5 * DAY);
    let newest = target(&env, 5, "newest", 2 * DAY);
    let running = sleep_in(&held);
    let r = run(&env, Mode::Low, &limits(size(&next)), false, &[]).await;
    assert_eq!((removed(&r), r.kept_process), (vec!["next".to_string()], 1), "{r:?}");
    assert_eq!(reason(&r, &held), working_in(&running));
    assert!(held.exists() && !next.exists() && newest.exists());
}

#[tokio::test]
async fn a_folder_used_in_the_last_hour_is_kept() {
    let env = env().await;
    let recent = target(&env, 5, "recent", 20 * 60);
    let r = run(&env, Mode::Low, &limits(u64::MAX), false, &[]).await;
    assert_eq!((r.removed, r.kept_recent), (0, 1), "{r:?}");
    assert_eq!(reason(&r, &recent), "used 20 min ago");
    assert!(recent.exists());
}

#[tokio::test]
async fn a_topic_with_a_working_agent_keeps_folders_used_in_the_last_six_hours() {
    let env = env().await;
    let three = target(&env, 5, "three", 3 * HOUR);
    let eight = target(&env, 5, "eight", 8 * HOUR);
    let r = run(&env, Mode::Low, &limits(u64::MAX), false, &[5]).await;
    assert_eq!((removed(&r), r.kept_live), (vec!["eight".to_string()], 1), "{r:?}");
    assert_eq!(reason(&r, &three), "in use: agent working in this topic, used 3 h ago");
    assert!(three.exists() && !eight.exists());
}

async fn run_when_topic_5_starts_working_mid_pass(env: &common::Env, mode: Mode, limits: &Limits) -> LowDiskReport {
    env.disk.set_path(&env.state.config.scratch_dir, 1, 0);
    let mut memory = Memory::new(Instant::now());
    let reads = std::cell::Cell::new(0);
    let live = || {
        reads.set(reads.get() + 1);
        std::future::ready(Ok(if reads.get() == 1 { BTreeSet::new() } else { BTreeSet::from([5]) }))
    };
    low_disk::pass_with(&env.state, mode, limits, false, &mut memory, live, Path::new("/proc")).await.unwrap()
}

#[tokio::test]
async fn a_topic_that_starts_working_during_a_pass_keeps_its_recent_folders() {
    let env = env().await;
    let three = target(&env, 5, "three", 3 * HOUR);
    let eight = target(&env, 5, "eight", 8 * HOUR);
    let r = run_when_topic_5_starts_working_mid_pass(&env, Mode::Low, &limits(u64::MAX)).await;
    assert_eq!((removed(&r), r.kept_live), (vec!["eight".to_string()], 1), "{r:?}");
    assert_eq!(reason(&r, &three), "in use: agent working in this topic, used 3 h ago");
    assert!(three.exists() && !eight.exists());
}

#[tokio::test]
async fn a_folder_that_becomes_busy_during_an_urgent_pass_only_goes_while_still_urgent() {
    let env = env().await;
    let free = target(&env, 6, "free", 9 * DAY);
    let busy = target(&env, 5, "busy", 3 * HOUR);
    let bounds = Limits { urgent: size(&free), ..limits(u64::MAX) };
    let r = run_when_topic_5_starts_working_mid_pass(&env, Mode::Urgent, &bounds).await;
    assert_eq!((removed(&r), r.not_needed), (vec!["free".to_string()], 1), "{r:?}");
    assert!(busy.exists());
    let still = Limits { urgent: 1 << 30, ..limits(u64::MAX) };
    let r = run_when_topic_5_starts_working_mid_pass(&env, Mode::Urgent, &still).await;
    assert_eq!(removed(&r), vec!["busy".to_string()], "{r:?}");
}

#[tokio::test]
async fn every_pass_removes_the_leftover_of_an_interrupted_removal() {
    let env = env().await;
    let left = env.state.config.scratch_dir.join("5/work/.nier-removing-1700000000000-0");
    std::fs::create_dir_all(left.join("debug")).unwrap();
    std::fs::write(left.join("debug/big.bin"), vec![1u8; 4096]).unwrap();
    let bounds = Limits { start: 0, ..limits(u64::MAX) };
    let r = run(&env, Mode::Low, &bounds, false, &[]).await;
    assert_eq!((r.removed, r.errors), (1, 0), "{r:?}");
    assert!(!left.exists());
}

struct Build {
    cargo: Child,
    go: PathBuf,
}

impl Drop for Build {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.go, "");
        let _ = self.cargo.wait();
    }
}

fn real_cargo_stopped_mid_build(krate: &Path, target: &Path) -> Build {
    std::fs::create_dir_all(krate.join("src")).unwrap();
    std::fs::write(krate.join("Cargo.toml"), "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n").unwrap();
    std::fs::write(krate.join("src/lib.rs"), "").unwrap();
    std::fs::write(krate.join("build.rs"), "fn main() {\n    std::fs::write(\"started\", \"\").unwrap();\n    for _ in 0..6000 {\n        if std::path::Path::new(\"go\").exists() || !std::path::Path::new(\"build.rs\").exists() {\n            break;\n        }\n        std::thread::sleep(std::time::Duration::from_millis(10));\n    }\n}\n").unwrap();
    let cargo = Command::new(env!("CARGO")).args(["build", "--offline", "--quiet"]).current_dir(krate).env("CARGO_TARGET_DIR", target).env_remove("CARGO_BUILD_TARGET_DIR").spawn().unwrap();
    let build = Build { cargo, go: krate.join("go") };
    let start = Instant::now();
    while !krate.join("started").exists() {
        assert!(start.elapsed() < Duration::from_secs(90), "the build did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    build
}

#[tokio::test]
async fn a_folder_a_real_cargo_is_building_into_is_kept_even_when_proc_shows_nothing() {
    let env = env_alone().await;
    let t = env.state.config.scratch_dir.join("5/work/target");
    std::fs::create_dir_all(t.parent().unwrap()).unwrap();
    let _build = real_cargo_stopped_mid_build(&env.dir.path().join("probe"), &t);
    let lock = std::fs::File::open(t.join("debug/.cargo-lock")).unwrap();
    assert!(lock.try_lock().is_err(), "a running build no longer locks .cargo-lock");
    let no_processes = tempfile::tempdir().unwrap();
    env.disk.set_path(&env.state.config.scratch_dir, 1, 0);
    let bounds = Limits { min_idle: Duration::ZERO, ..limits(u64::MAX) };
    let mut memory = Memory::new(Instant::now());
    let r = low_disk::pass_with(&env.state, Mode::Low, &bounds, false, &mut memory, || std::future::ready(Ok(BTreeSet::new())), no_processes.path()).await.unwrap();
    assert_eq!(r.removed, 0, "{r:?}");
    assert!(t.join("debug/.cargo-lock").exists(), "{r:?}");
}

#[tokio::test]
async fn urgent_mode_takes_recent_folders_only_until_urgency_ends_and_never_a_used_one() {
    let env = env().await;
    let held = target(&env, 5, "held", 50 * 60);
    let older = target(&env, 5, "older", 30 * 60);
    let newer = target(&env, 5, "newer", 10 * 60);
    let running = sleep_in(&held);
    let bounds = Limits { urgent: size(&older), ..limits(u64::MAX) };
    let r = run(&env, Mode::Urgent, &bounds, false, &[5]).await;
    assert_eq!((removed(&r), r.not_needed, r.kept_process), (vec!["older".to_string()], 1, 1), "{r:?}");
    assert_eq!(reason(&r, &held), working_in(&running));
    assert!(held.exists() && !older.exists() && newer.exists());
}

#[tokio::test]
async fn size_mode_trims_only_the_topic_over_its_limit_oldest_first() {
    let env = env().await;
    let a = target(&env, 5, "a", 4 * DAY);
    let b = target(&env, 5, "b", 3 * DAY);
    let c = target(&env, 5, "c", 2 * DAY);
    let other = target(&env, 6, "other", 9 * DAY);
    let bounds = Limits { topic_max: size(&a) * 5 / 4, ..limits(u64::MAX) };
    let r = run(&env, Mode::Size, &bounds, false, &[]).await;
    assert_eq!((removed(&r), r.not_needed), (vec!["a".to_string(), "b".to_string()], 1), "{r:?}");
    assert!(!a.exists() && !b.exists() && c.exists() && other.exists());
}

#[tokio::test]
async fn size_mode_counts_a_used_folder_but_does_not_remove_it() {
    let env = env().await;
    let held = target(&env, 5, "held", 4 * DAY);
    let d = target(&env, 5, "d", 3 * DAY);
    let e = target(&env, 5, "e", 2 * DAY);
    let _running = sleep_in(&held);
    let bounds = Limits { topic_max: size(&d) * 9 / 4, ..limits(u64::MAX) };
    let r = run(&env, Mode::Size, &bounds, false, &[]).await;
    assert_eq!((removed(&r), r.kept_process), (vec!["d".to_string()], 1), "{r:?}");
    assert!(held.exists() && !d.exists() && e.exists());
}

#[tokio::test]
async fn a_dry_run_lists_in_the_same_order_and_removes_nothing() {
    let env = env().await;
    let young = target(&env, 5, "young", 2 * DAY);
    let old = target(&env, 6, "old", 8 * DAY);
    let r = run(&env, Mode::Low, &limits(u64::MAX), true, &[]).await;
    assert_eq!(removed(&r), vec!["old".to_string(), "young".to_string()], "{r:?}");
    assert!(r.entries.iter().all(|e| e.status == scratch_sweep::STATUS_PLANNED));
    assert!(young.exists() && old.exists());
}

async fn warnings(env: &common::Env) -> Vec<nier::db::items::ItemRow> {
    nier::db::items::list(&env.state.pool, None, None, true).await.unwrap().into_iter().filter(|r| r.name.as_deref().is_some_and(|n| n.starts_with("disk-full:"))).collect()
}

#[tokio::test]
async fn an_urgent_pass_warns_once_about_a_used_folder_and_closes_the_warning_when_space_is_back() {
    let env = env().await;
    env.new_thread("builds").await;
    let topic = nier::db::topics::get_topic_by_name(&env.state.pool, "builds").await.unwrap().unwrap().id;
    let held = target(&env, topic, "held", 9 * DAY);
    let running = sleep_in(&held);
    let bounds = Limits { urgent: 1 << 30, ..limits(u64::MAX) };
    run(&env, Mode::Urgent, &bounds, true, &[]).await;
    assert!(warnings(&env).await.is_empty(), "a dry run writes nothing");
    run(&env, Mode::Urgent, &bounds, false, &[]).await;
    run(&env, Mode::Urgent, &bounds, false, &[]).await;
    let made = warnings(&env).await;
    assert_eq!(made.len(), 1, "{made:?}");
    let item = &made[0];
    assert_eq!((item.kind.as_str(), item.owner.as_str(), item.state.as_str(), item.topic_id), ("later", "person", "open", Some(topic)));
    assert_eq!(item.name.as_deref(), Some(format!("disk-full:{}", held.display()).as_str()));
    let user = format!("{SLEEPER} (pid {})", running.0.id());
    let shown = Path::new(&topic.to_string()).join("work").join("held");
    assert!(item.text.contains(&format!("because {user} is using it")) && item.text.contains(&shown.display().to_string()), "{}", item.text);
    env.disk.set_path(&env.state.config.scratch_dir, 1, 1 << 30);
    let mut memory = Memory::new(Instant::now());
    low_disk::pass_with(&env.state, Mode::Size, &bounds, false, &mut memory, || std::future::ready(Ok(BTreeSet::new())), Path::new("/proc")).await.unwrap();
    let closed = warnings(&env).await;
    assert_eq!((closed[0].state.as_str(), closed[0].closed_line.as_deref()), ("closed", Some("disk space is back")));
    assert!(held.exists());
}

#[tokio::test]
async fn the_agent_route_runs_a_low_disk_pass_dry_by_default_and_not_above_the_start_level() {
    let env = env().await;
    let old = target(&env, 5, "old", 30 * DAY);
    let key = nier::services::agent_keys::create(&env.state.pool, "agent", "write").await.unwrap();
    let auth = format!("Bearer {key}");
    env.disk.set_path(&env.state.config.scratch_dir, 1, 10 << 30);
    let (s, v) = env.call_with("POST", "/api/agent/scratch/sweep", Some(json!({"low_disk": true})), &[("authorization", auth.as_str())]).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["mode"].clone(), v["dry_run"].clone(), v["removed"].clone()), (json!("low"), json!(true), json!(1)), "{v}");
    assert!(old.exists());
    env.disk.set_path(&env.state.config.scratch_dir, 1, 60 << 30);
    let (s, v) = env.call_with("POST", "/api/agent/scratch/sweep", Some(json!({"low_disk": true, "dry_run": false})), &[("authorization", auth.as_str())]).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["removed"].clone(), v["not_needed"].clone()), (json!(0), json!(1)), "{v}");
    assert!(old.exists());
}

#[tokio::test]
async fn a_cargo_test_rerun_during_urgent_passes_keeps_its_target() {
    let env = env_alone().await;
    let krate = env.state.config.scratch_dir.join("5/work/probe");
    for folder in ["src", "tests", ".cargo"] {
        std::fs::create_dir_all(krate.join(folder)).unwrap();
    }
    std::fs::write(krate.join("Cargo.toml"), "[package]\nname = \"probe\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[lib]\ndoctest = false\n\n[workspace]\n").unwrap();
    std::fs::write(krate.join("src/lib.rs"), "").unwrap();
    std::fs::write(krate.join("tests/t.rs"), "#[test]\nfn runs() {}\n").unwrap();
    // Widens the moment between cargo's unlock and the test program, when only cargo itself shows.
    let shell = if cfg!(windows) { "C:/Program Files/Git/bin/sh.exe" } else { "sh" };
    std::fs::write(krate.join(".cargo/config.toml"), format!("[target.'cfg(all())']\nrunner = [\"{shell}\", \"-c\", \"sleep 0.5; exec \\\"$@\\\"\", \"sh\"]\n")).unwrap();
    let runs = std::thread::spawn(move || {
        let mut failed = Vec::new();
        for _ in 0..6 {
            let out = Command::new(env!("CARGO")).args(["test", "--offline", "--quiet"]).current_dir(&krate).env_remove("CARGO_TARGET_DIR").env_remove("CARGO_BUILD_TARGET_DIR").output().unwrap();
            if !out.status.success() {
                failed.push(String::from_utf8_lossy(&out.stderr).into_owned());
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        failed
    });
    let bounds = Limits { min_idle: Duration::ZERO, urgent: u64::MAX, ..limits(u64::MAX) };
    let mut removed = 0;
    while !runs.is_finished() {
        removed += run(&env, Mode::Urgent, &bounds, false, &[]).await.removed;
    }
    let failed = runs.join().unwrap();
    assert!(failed.is_empty(), "{} of 6 runs lost their target, {removed} removals: {:?}", failed.len(), failed.first());
    assert!(removed > 0, "no pass removed the target between two runs");
}

#[tokio::test]
async fn an_idle_target_is_still_removed_while_the_pass_holds_its_locks() {
    let env = env().await;
    let t = target(&env, 5, "target", 2 * DAY);
    std::fs::write(t.join("debug/.cargo-lock"), "").unwrap();
    age(&t.join("debug/.cargo-lock"), 2 * DAY);
    age(&t.join("debug"), 2 * DAY);
    let r = run(&env, Mode::Low, &limits(u64::MAX), false, &[]).await;
    assert_eq!((removed(&r), r.kept_process), (vec!["target".to_string()], 0), "{r:?}");
    assert!(!t.exists());
}
