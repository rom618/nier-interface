mod common;
use nier::services::scratch_sweep;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime};

const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# cargo cache dir\n";

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn age(path: &Path, hours: u64) {
    let t = SystemTime::now() - Duration::from_secs(hours * 3600);
    let f = std::fs::File::open(path).unwrap();
    f.set_modified(t).unwrap();
}

struct Fx {
    env: common::Env,
    main: PathBuf,
    work: PathBuf,
}

async fn fixture() -> Fx {
    let env = common::env().await;
    let root = env.dir.path().to_path_buf();
    let origin = root.join("origin.git");
    let main = root.join("repos/app");
    std::fs::create_dir_all(&origin).unwrap();
    std::fs::create_dir_all(&main).unwrap();
    git(&origin, &["init", "--bare", "-q"]);
    git(&main, &["init", "-q"]);
    std::fs::write(main.join("a.txt"), "a\n").unwrap();
    git(&main, &["add", "a.txt"]);
    git(&main, &["commit", "-q", "-m", "first"]);
    git(&main, &["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&main, &["push", "-q", "origin", "main"]);
    git(&main, &["fetch", "-q", "origin"]);
    let work = env.state.config.scratch_dir.join("5/work");
    std::fs::create_dir_all(&work).unwrap();
    Fx { env, main, work }
}

fn worktree(fx: &Fx, name: &str, commit: bool) -> PathBuf {
    worktree_at(fx, name, name, commit)
}

fn worktree_at(fx: &Fx, rel: &str, branch: &str, commit: bool) -> PathBuf {
    let wt = fx.work.join(rel);
    git(&fx.main, &["worktree", "add", "-q", "-b", branch, wt.to_str().unwrap(), "origin/main"]);
    if commit {
        std::fs::write(wt.join("b.txt"), "b\n").unwrap();
        git(&wt, &["add", "b.txt"]);
        git(&wt, &["commit", "-q", "-m", "work"]);
    }
    wt
}

fn old(wt: &Path) {
    age(wt, 30);
    age(&wt.join(".git"), 30);
}

fn target(fx: &Fx, name: &str, days: u64) -> PathBuf {
    let t = fx.work.join(name);
    std::fs::create_dir_all(t.join("debug")).unwrap();
    std::fs::write(t.join("CACHEDIR.TAG"), TAG).unwrap();
    std::fs::write(t.join("debug/big.bin"), vec![0u8; 4096]).unwrap();
    for p in [t.join("debug/big.bin"), t.join("debug"), t.join("CACHEDIR.TAG"), t.clone()] {
        age(&p, days * 24);
    }
    t
}

fn rustc_target(fx: &Fx, name: &str, days: u64) -> PathBuf {
    let t = fx.work.join(name);
    std::fs::create_dir_all(t.join("debug")).unwrap();
    std::fs::write(t.join(".rustc_info.json"), "{}").unwrap();
    std::fs::write(t.join("debug/big.bin"), vec![0u8; 4096]).unwrap();
    for p in [t.join("debug/big.bin"), t.join("debug"), t.join(".rustc_info.json"), t.clone()] {
        age(&p, days * 24);
    }
    t
}

#[tokio::test]
async fn an_idle_merged_clean_worktree_is_removed_and_pruned() {
    let fx = fixture().await;
    let wt = worktree(&fx, "done", false);
    old(&wt);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.targets, r.errors), (1, 0, 0), "{r:?}");
    assert!(!wt.exists());
    let list = Command::new("git").arg("-C").arg(&fx.main).args(["worktree", "list"]).output().unwrap();
    assert!(!String::from_utf8_lossy(&list.stdout).contains("done"));
}

#[tokio::test]
async fn an_unmerged_dirty_or_fresh_worktree_stays() {
    let fx = fixture().await;
    let unmerged = worktree(&fx, "unmerged", true);
    let dirty = worktree(&fx, "dirty", false);
    std::fs::write(dirty.join("a.txt"), "changed\n").unwrap();
    let untracked = worktree(&fx, "untracked", false);
    std::fs::write(untracked.join("notes.md"), "kept\n").unwrap();
    let fresh = worktree(&fx, "fresh", false);
    for w in [&unmerged, &dirty, &untracked] {
        old(w);
    }
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.errors), (0, 0), "{r:?}");
    assert!(unmerged.exists() && dirty.exists() && untracked.exists() && fresh.exists());
    let reasons: Vec<&str> = r.skipped.iter().map(|s| s.reason.as_str()).collect();
    assert!(reasons.contains(&"commits not merged into main") && reasons.contains(&"uncommitted changes") && reasons.contains(&"changed within 24 h"), "{reasons:?}");
}

#[tokio::test]
async fn an_old_cargo_target_goes_and_a_fresh_one_stays() {
    let fx = fixture().await;
    let stale = target(&fx, "target-old", 5);
    let recent = target(&fx, "target-new", 1);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.targets, r.errors), (0, 1, 0), "{r:?}");
    assert!(r.bytes >= 4096);
    assert!(!stale.exists() && recent.exists());
}

#[tokio::test]
async fn a_target_nested_in_a_kept_worktree_is_swept_and_the_worktree_stays() {
    let fx = fixture().await;
    let wt = worktree(&fx, "active", true);
    old(&wt);
    let nested = wt.join("target");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("CACHEDIR.TAG"), TAG).unwrap();
    age(&nested.join("CACHEDIR.TAG"), 100);
    age(&nested, 100);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.targets), (0, 1), "{r:?}");
    assert!(wt.exists() && !nested.exists());
}

#[tokio::test]
async fn a_dry_run_removes_nothing_and_lists_what_would_go() {
    let fx = fixture().await;
    let wt = worktree(&fx, "done", false);
    old(&wt);
    let stale = target(&fx, "target-old", 5);
    let r = scratch_sweep::run(&fx.env.state, true).await.unwrap();
    assert_eq!((r.worktrees, r.targets), (1, 1), "{r:?}");
    assert!(r.entries.iter().all(|e| e.status == scratch_sweep::STATUS_PLANNED));
    assert!(wt.exists() && stale.exists());
}

#[tokio::test]
async fn the_agent_route_defaults_to_a_dry_run_and_applies_on_request() {
    let fx = fixture().await;
    let stale = target(&fx, "target-old", 5);
    let key = nier::services::agent_keys::create(&fx.env.state.pool, "agent", "write").await.unwrap();
    let auth = format!("Bearer {key}");
    let (s, v) = fx.env.call_with("POST", "/api/agent/scratch/sweep", None, &[("authorization", auth.as_str())]).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["dry_run"].clone(), v["targets"].clone()), (json!(true), json!(1)));
    assert!(stale.exists());
    let (s, v) = fx.env.call_with("POST", "/api/agent/scratch/sweep", Some(json!({"dry_run": false})), &[("authorization", auth.as_str())]).await;
    assert_eq!(s, 200, "{v}");
    assert!(!stale.exists());
}

#[tokio::test]
async fn a_merged_worktree_under_claude_worktrees_is_removed() {
    let fx = fixture().await;
    std::fs::create_dir_all(fx.work.join("repo/.git")).unwrap();
    let wt = worktree_at(&fx, "repo/.claude/worktrees/a", "agent-a", false);
    old(&wt);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.targets, r.errors), (1, 0, 0), "{r:?}");
    assert!(!wt.exists());
}

#[tokio::test]
async fn an_old_target_inside_a_kept_claude_worktree_is_removed() {
    let fx = fixture().await;
    std::fs::create_dir_all(fx.work.join("repo/.git")).unwrap();
    let wt = worktree_at(&fx, "repo/.claude/worktrees/a", "agent-a", true);
    old(&wt);
    let nested = wt.join("target");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("CACHEDIR.TAG"), TAG).unwrap();
    age(&nested.join("CACHEDIR.TAG"), 100);
    age(&nested, 100);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.targets), (0, 1), "{r:?}");
    assert!(wt.exists() && !nested.exists());
}

#[tokio::test]
async fn a_target_known_only_by_rustc_info_is_removed_when_idle() {
    let fx = fixture().await;
    let shared = rustc_target(&fx, "target-shared", 4);
    let fresh = rustc_target(&fx, "target-fresh", 1);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.targets, r.errors), (1, 0), "{r:?}");
    assert!(!shared.exists() && fresh.exists());
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn sleep_in(dir: &Path) -> Running {
    Running(Command::new("sleep").arg("60").current_dir(dir).spawn().unwrap())
}

fn sleep_reading(file: &Path) -> Running {
    let child = Running(Command::new("sh").args(["-c", "exec 3<\"$1\"; exec sleep 60", "_"]).arg(file).spawn().unwrap());
    let comm = format!("/proc/{}/comm", child.0.id());
    let start = SystemTime::now();
    while std::fs::read_to_string(&comm).unwrap().trim() != "sleep" {
        assert!(start.elapsed().unwrap() < Duration::from_secs(10), "sleep did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    child
}

fn cargo_building_into(fx: &Fx, target: &Path) -> Running {
    let bin = fx.env.dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink("/bin/sh", bin.join("cargo")).unwrap();
    Running(Command::new(bin.join("cargo")).args(["-c", "read line"]).env("CARGO_TARGET_DIR", target).current_dir(&bin).stdin(Stdio::piped()).spawn().unwrap())
}

#[tokio::test]
async fn an_idle_target_a_process_uses_is_kept() {
    let fx = fixture().await;
    let by_cwd = target(&fx, "target-cwd", 4);
    let by_file = target(&fx, "target-file", 4);
    let by_env = target(&fx, "target-env", 4);
    let free = target(&fx, "target-free", 4);
    let a = sleep_in(&by_cwd);
    let b = sleep_reading(&by_file.join("debug/big.bin"));
    let c = cargo_building_into(&fx, &by_env);
    let (layer, mut feed) = nier::services::applog::channel();
    let guard = tracing::subscriber::set_default(tracing_subscriber::layer::SubscriberExt::with(tracing_subscriber::registry(), layer));
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    drop(guard);
    assert_eq!((r.targets, r.errors), (1, 0), "{r:?}");
    assert!(by_cwd.exists() && by_file.exists() && by_env.exists() && !free.exists());
    let reason = |dir: &Path| r.skipped.iter().find(|s| s.path == dir.to_string_lossy()).map(|s| s.reason.clone()).unwrap_or_default();
    assert_eq!(reason(&by_cwd), format!("in use: sleep pid {} (cwd)", a.0.id()));
    assert_eq!(reason(&by_file), format!("in use: sleep pid {} (open file)", b.0.id()));
    assert_eq!(reason(&by_env), format!("in use: cargo pid {} (CARGO_TARGET_DIR)", c.0.id()));
    let done = feed.drain().into_iter().find(|l| l.msg == "scratch sweep done").expect("the report line");
    assert_eq!(done.fields.get("kept_in_use"), Some(&json!(3)), "{done:?}");
}

#[tokio::test]
async fn a_merged_old_worktree_a_process_works_in_is_kept() {
    let fx = fixture().await;
    let wt = worktree(&fx, "done", false);
    old(&wt);
    let running = sleep_in(&wt);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.errors), (0, 0), "{r:?}");
    assert!(wt.exists());
    assert_eq!(r.skipped[0].reason, format!("in use: sleep pid {} (cwd)", running.0.id()));
}
