mod common;
use nier::services::scratch_sweep;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime};

const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";

const LONG_AGO: u64 = 40 * 24;

fn git(dir: &Path, args: &[&str]) {
    let then = SystemTime::now() - Duration::from_secs(LONG_AGO * 3600);
    let date = format!("@{} +0000", then.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs());
    let out = Command::new("git")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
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
    nier::platform::files::set_dir_mtime(path, t).unwrap();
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
    let work = env.state.config.scratch_dir.join("5").join("work");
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

fn age_tree(dir: &Path, hours: u64) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let kind = e.file_type().unwrap();
        if kind.is_dir() {
            age_tree(&e.path(), hours);
        } else if kind.is_file() {
            age(&e.path(), hours);
        }
    }
    age(dir, hours);
}

fn age_all(wt: &Path, hours: u64) {
    age_tree(wt, hours);
    let link = std::fs::read_to_string(wt.join(".git")).unwrap();
    let gitdir = PathBuf::from(link.strip_prefix("gitdir:").unwrap().trim());
    for p in [wt.to_path_buf(), wt.join(".git"), gitdir.join("HEAD"), gitdir.join("logs/HEAD"), gitdir.join("index")] {
        age(&p, hours);
    }
}

fn old(wt: &Path) {
    age_all(wt, 30);
}

fn ancient(wt: &Path) {
    age_all(wt, 30 * 24);
}

async fn questions(fx: &Fx) -> Vec<nier::db::items::ItemRow> {
    let mut all = nier::db::items::list(&fx.env.state.pool, None, None, true).await.unwrap();
    all.retain(|r| r.name.as_deref().is_some_and(|n| n.starts_with("worktree:")));
    all.sort_by_key(|r| r.id);
    all
}

fn reason_of(r: &scratch_sweep::SweepReport, dir: &Path) -> String {
    r.skipped.iter().find(|s| Path::new(&s.path) == dir).map(|s| s.reason.clone()).unwrap_or_default()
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

#[cfg(windows)]
fn sleep_reading(file: &Path) -> Running {
    Running(sleeper().stdin(std::fs::File::open(file).unwrap()).spawn().unwrap())
}

#[cfg(unix)]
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
    #[cfg(unix)]
    std::os::unix::fs::symlink("/bin/sh", bin.join("cargo")).unwrap();
    Running(Command::new(bin.join("cargo")).args(["-c", "read line"]).env("CARGO_TARGET_DIR", target).current_dir(&bin).stdin(Stdio::piped()).spawn().unwrap())
}

fn capture() -> (nier::services::applog::Feed, (tracing::Dispatch, tracing::subscriber::DefaultGuard)) {
    // With a single dispatcher, tracing asks whichever test thread reaches a log line first whether anyone wants it.
    let second = tracing::Dispatch::new(tracing_subscriber::registry());
    let (layer, feed) = nier::services::applog::channel();
    let guard = tracing::subscriber::set_default(tracing_subscriber::layer::SubscriberExt::with(tracing_subscriber::registry(), layer));
    (feed, (second, guard))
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
    // On Windows a running cargo keeps every folder: tests/sweep_windows.rs.
    let c = cfg!(unix).then(|| cargo_building_into(&fx, &by_env));
    let (mut feed, guard) = capture();
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    drop(guard);
    assert_eq!((r.targets, r.errors), (if c.is_some() { 1 } else { 2 }, 0), "{r:?}");
    assert!(by_cwd.exists() && by_file.exists() && by_env.exists() == c.is_some() && !free.exists());
    let reason = |dir: &Path| reason_of(&r, dir);
    assert_eq!(reason(&by_cwd), working_in(&a));
    assert_eq!(reason(&by_file), format!("in use: {} (open file)", user_of(&b)));
    if let Some(c) = &c {
        assert_eq!(reason(&by_env), format!("in use: cargo pid {} (CARGO_TARGET_DIR)", c.0.id()));
    }
    let done = feed.drain().into_iter().find(|l| l.msg == "scratch sweep done").expect("the report line");
    assert_eq!(done.fields.get("kept_in_use"), Some(&json!(if cfg!(windows) { 2 } else { 3 })), "{done:?}");
    assert!(done.fields.get("unreadable_processes").is_some_and(|v| v.is_u64()), "{done:?}");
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
    assert_eq!(r.skipped[0].reason, working_in(&running));
}

#[tokio::test]
async fn an_old_unmerged_worktree_becomes_one_question() {
    let fx = fixture().await;
    let wt = worktree(&fx, "idea", true);
    ancient(&wt);
    let dry = scratch_sweep::run(&fx.env.state, true).await.unwrap();
    assert_eq!((dry.asked, reason_of(&dry, &wt)), (0, "would ask you".to_string()), "{dry:?}");
    assert!(questions(&fx).await.is_empty());
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.asked, r.worktrees, r.errors), (1, 0, 0), "{r:?}");
    assert_eq!(r.entries[0].status, scratch_sweep::STATUS_ASKED);
    let made = questions(&fx).await;
    let q = &made[0];
    assert_eq!((made.len(), q.kind.as_str(), q.owner.as_str(), q.state.as_str(), q.blocking), (1, "decision", "person", "open", false));
    assert_eq!(serde_json::from_str::<serde_json::Value>(q.choices_json.as_deref().unwrap()).unwrap(), json!([{"id": "remove", "label": "Remove"}, {"id": "keep", "label": "Keep"}]));
    let body: serde_json::Value = serde_json::from_str(q.body.as_deref().unwrap()).unwrap();
    assert_eq!((body["verb"].clone(), body["branch"].clone()), (json!("scratch-worktree"), json!("idea")));
    assert!(q.text.starts_with("Old worktree not merged: idea (branch idea, 1 commit not in main, 1 not pushed, last change "), "{}", q.text);
    assert!(q.text.ends_with("The branch stays in the repository with its 1 unpushed commit."), "{}", q.text);
    let again = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((again.asked, reason_of(&again, &wt)), (0, format!("waiting for your answer (item #{})", q.id)));
    assert_eq!(questions(&fx).await.len(), 1);
    assert!(wt.exists());
}

#[tokio::test]
async fn a_worktree_changed_ten_days_ago_is_not_asked_about() {
    let fx = fixture().await;
    let wt = worktree(&fx, "young", true);
    age_all(&wt, 10 * 24);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.asked, reason_of(&r, &wt)), (0, "commits not merged into main".to_string()), "{r:?}");
    assert!(questions(&fx).await.is_empty());
}

#[tokio::test]
async fn the_question_warns_about_uncommitted_changes_and_about_commits_on_no_branch() {
    let fx = fixture().await;
    let dirty = worktree(&fx, "dirty", false);
    std::fs::write(dirty.join("notes.md"), "n\n").unwrap();
    ancient(&dirty);
    let detached = worktree(&fx, "loose", false);
    git(&detached, &["checkout", "-q", "--detach"]);
    std::fs::write(detached.join("c.txt"), "c\n").unwrap();
    git(&detached, &["add", "c.txt"]);
    git(&detached, &["commit", "-q", "-m", "loose"]);
    ancient(&detached);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.asked, r.errors), (2, 0), "{r:?}");
    let texts: Vec<String> = questions(&fx).await.into_iter().map(|q| q.text).collect();
    assert!(texts.iter().any(|t| t.contains("dirty") && t.ends_with("Removing it would lose 1 uncommitted file. The branch stays in the repository.")), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("(no branch, 1 commit not in main") && t.contains("1 commit on no branch (") && t.ends_with("loose); git would delete it after a while.")), "{texts:?}");
}

#[tokio::test]
async fn a_kept_worktree_is_asked_again_only_after_a_new_commit() {
    let fx = fixture().await;
    let wt = worktree(&fx, "idea", true);
    ancient(&wt);
    scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let id = questions(&fx).await[0].id;
    assert!(nier::db::items::select(&fx.env.state.pool, id, Some("keep"), None, 1).await.unwrap());
    assert!(nier::db::items::close_from(&fx.env.state.pool, id, "selected", "kept", nier::db::items::By::Person, 2).await.unwrap());
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.asked, reason_of(&r, &wt)), (0, format!("kept by you (item #{id})")), "{r:?}");
    std::fs::write(wt.join("d.txt"), "d\n").unwrap();
    git(&wt, &["add", "d.txt"]);
    git(&wt, &["commit", "-q", "-m", "more"]);
    ancient(&wt);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!(r.asked, 1, "{r:?}");
    assert_eq!(questions(&fx).await.len(), 2);
}

#[tokio::test]
async fn the_oldest_worktrees_are_asked_first_and_the_rest_wait() {
    let fx = fixture().await;
    let younger = worktree(&fx, "a-younger", true);
    let older = worktree(&fx, "b-older", true);
    age_all(&younger, 25 * 24);
    age_all(&older, 35 * 24);
    let r = scratch_sweep::run_with(&fx.env.state, false, 1).await.unwrap();
    assert_eq!((r.asked, reason_of(&r, &younger)), (1, "not asked yet: 1 questions already open".to_string()), "{r:?}");
    assert_eq!(Path::new(&r.entries[0].path), older);
}

#[tokio::test]
async fn a_fresh_commit_counts_even_when_the_folder_looks_old() {
    let fx = fixture().await;
    let wt = worktree(&fx, "busy", false);
    let out = Command::new("git").arg("-C").arg(&wt).args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "now"]).output().unwrap();
    assert!(out.status.success());
    ancient(&wt);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.asked, r.worktrees, reason_of(&r, &wt)), (0, 0, "changed within 24 h".to_string()), "{r:?}");
}

#[tokio::test]
async fn a_merged_worktree_that_holds_a_kept_one_stays() {
    let fx = fixture().await;
    let outer = worktree(&fx, "outer", false);
    std::fs::write(fx.main.join(".git/info/exclude"), ".claude/\n").unwrap();
    let inner = worktree_at(&fx, "outer/.claude/worktrees/inner", "inner", true);
    old(&outer);
    old(&inner);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, reason_of(&r, &outer)), (0, "holds another worktree".to_string()), "{r:?}");
    assert!(outer.exists() && inner.exists());
}

async fn asked_about(fx: &Fx, name: &str) -> (PathBuf, i64) {
    let wt = worktree(fx, name, true);
    ancient(&wt);
    scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let id = questions(fx).await.last().unwrap().id;
    (wt, id)
}

async fn answer(fx: &Fx, id: i64, choice: &str) -> (u16, serde_json::Value) {
    let (status, body) = fx.env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": choice}))).await;
    (status.as_u16(), body)
}

async fn row(fx: &Fx, id: i64) -> nier::db::items::ItemRow {
    nier::db::items::get(&fx.env.state.pool, id).await.unwrap().unwrap()
}

fn git_text(dir: &Path, args: &[&str]) -> String {
    String::from_utf8_lossy(&Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().stdout).into_owned()
}

#[tokio::test]
async fn answering_remove_deletes_the_worktree_and_keeps_the_branch() {
    let fx = fixture().await;
    let (wt, id) = asked_about(&fx, "idea").await;
    let (status, body) = answer(&fx, id, "remove").await;
    assert_eq!(status, 200, "{body}");
    assert!(!wt.exists());
    assert!(!git_text(&fx.main, &["worktree", "list"]).contains("work/idea"));
    assert!(git_text(&fx.main, &["branch", "--list", "idea"]).contains("idea"));
    let item = row(&fx, id).await;
    assert_eq!((item.state.as_str(), item.choice.as_deref(), item.closed_line.as_deref(), item.closed_by.as_deref()), ("closed", Some("remove"), Some("removed; branch idea kept"), Some("person")));
    assert_eq!(body["result"]["summary"], json!("removed; branch idea kept"), "{body}");
    assert_eq!(answer(&fx, id, "remove").await.0, 409);
}

#[tokio::test]
async fn answering_keep_leaves_the_folder() {
    let fx = fixture().await;
    let (wt, id) = asked_about(&fx, "idea").await;
    assert_eq!(answer(&fx, id, "yes").await.0, 400);
    let (status, body) = answer(&fx, id, "keep").await;
    assert_eq!(status, 200, "{body}");
    let item = row(&fx, id).await;
    assert_eq!((item.state.as_str(), item.choice.as_deref(), item.closed_line.as_deref()), ("closed", Some("keep"), Some("kept")));
    assert!(wt.exists());
}

#[tokio::test]
async fn answering_remove_while_a_process_works_there_is_refused() {
    let fx = fixture().await;
    let (wt, id) = asked_about(&fx, "idea").await;
    let running = sleep_in(&wt);
    let (status, body) = answer(&fx, id, "remove").await;
    assert_eq!(status, 409, "{body}");
    assert!(body.to_string().contains(&user_of(&running)), "{body}");
    assert!(wt.exists());
    assert_eq!(row(&fx, id).await.state, "open");
}

#[tokio::test]
async fn answering_remove_after_a_new_commit_or_new_changes_removes_nothing() {
    let fx = fixture().await;
    let (wt, id) = asked_about(&fx, "idea").await;
    std::fs::write(wt.join("d.txt"), "d\n").unwrap();
    git(&wt, &["add", "d.txt"]);
    git(&wt, &["commit", "-q", "-m", "more"]);
    assert_eq!(answer(&fx, id, "remove").await.0, 200);
    let line = "not removed: the worktree changed since the question";
    assert_eq!(row(&fx, id).await.closed_line.as_deref(), Some(line));
    let (other, second) = asked_about(&fx, "other").await;
    std::fs::write(other.join("notes.md"), "n\n").unwrap();
    assert_eq!(answer(&fx, second, "remove").await.0, 200);
    assert_eq!(row(&fx, second).await.closed_line.as_deref(), Some(line));
    assert!(wt.exists() && other.join("notes.md").exists());
    ancient(&other);
    scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let again = questions(&fx).await.pop().unwrap();
    assert!(again.id > second && again.text.contains("Removing it would lose 1 uncommitted file."), "{again:?}");
}

#[tokio::test]
async fn answering_remove_for_a_folder_deleted_by_hand_says_so() {
    let fx = fixture().await;
    let (wt, id) = asked_about(&fx, "idea").await;
    std::fs::remove_dir_all(&wt).unwrap();
    assert_eq!(answer(&fx, id, "remove").await.0, 200);
    assert_eq!(row(&fx, id).await.closed_line.as_deref(), Some("already gone"));
}

#[tokio::test]
async fn a_decision_without_the_verb_is_answered_as_before() {
    let fx = fixture().await;
    let n = nier::db::items::NewItem { kind: "decision".into(), text: "Which one?".into(), choices_json: Some(json!([{"id": "a", "label": "A"}]).to_string()), ..Default::default() };
    let id = nier::services::items::create(&fx.env.state, n).await.unwrap().id;
    let (status, body) = answer(&fx, id, "a").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(row(&fx, id).await.state, "selected");
}

fn cargo_marks(dir: &Path) {
    std::fs::create_dir_all(dir.join("debug")).unwrap();
    std::fs::write(dir.join(".rustc_info.json"), "{}").unwrap();
    std::fs::write(dir.join("CACHEDIR.TAG"), TAG).unwrap();
}

fn survivors<'a>(paths: &[&'a Path]) -> Vec<&'a Path> {
    paths.iter().copied().filter(|p| p.exists()).collect()
}

#[tokio::test]
async fn a_folder_with_cargo_marks_and_other_content_is_not_a_build_folder() {
    let fx = fixture().await;
    let clone = fx.work.join("clone");
    git(&fx.work, &["clone", "-q", fx.env.dir.path().join("origin.git").to_str().unwrap(), "clone"]);
    cargo_marks(&clone);
    std::fs::write(clone.join("unpushed.txt"), "only here\n").unwrap();
    let wt = worktree(&fx, "wt", true);
    cargo_marks(&wt);
    let notes = fx.work.join("notes");
    cargo_marks(&notes);
    std::fs::write(notes.join("notes.md"), "mine\n").unwrap();
    let venv = fx.work.join("venv");
    std::fs::create_dir_all(venv.join("bin")).unwrap();
    std::fs::write(venv.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
    std::fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
    let bare_tag = fx.work.join("bare-tag");
    std::fs::create_dir_all(&bare_tag).unwrap();
    std::fs::write(bare_tag.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
    let nested_clone = fx.work.join("shared");
    cargo_marks(&nested_clone);
    std::fs::create_dir_all(nested_clone.join("mine/build")).unwrap();
    std::fs::create_dir_all(nested_clone.join("mine/.git")).unwrap();
    let all = [&clone, &wt, &notes, &venv, &bare_tag, &nested_clone];
    for d in all {
        age_tree(d, 100);
    }
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let all: Vec<&Path> = all.iter().map(|p| p.as_path()).collect();
    assert_eq!(survivors(&all), all, "{r:?}");
}

#[tokio::test]
async fn a_build_folder_with_triples_custom_profiles_and_docs_still_goes() {
    let fx = fixture().await;
    let t = target(&fx, "target-full", 5);
    for d in ["release/deps", "doc/app", "package", "tmp", "fast/.fingerprint", "x86_64-unknown-linux-gnu/debug/deps", "x86_64-unknown-linux-gnu/debug/.fingerprint", "wasm32-unknown-unknown/release/.fingerprint", "wasm32-unknown-unknown/release/build"] {
        std::fs::create_dir_all(t.join(d)).unwrap();
    }
    std::fs::write(t.join("x86_64-unknown-linux-gnu/CACHEDIR.TAG"), TAG).unwrap();
    std::fs::write(t.join(".rustc_info.json"), "{}").unwrap();
    std::fs::write(t.join(".future-incompat-report.json"), "{}").unwrap();
    age_tree(&t, 100);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.targets, r.errors), (1, 0), "{r:?}");
    assert!(!t.exists());
}

fn build_at(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir.join("debug")).unwrap();
    std::fs::write(dir.join("CACHEDIR.TAG"), TAG).unwrap();
    std::fs::write(dir.join("debug/big.bin"), vec![0u8; 4096]).unwrap();
    age_tree(dir, 100);
    dir.to_path_buf()
}

#[tokio::test]
async fn a_symlink_never_leads_the_sweep_out_of_the_work_folder() {
    use common::symlink_dir;
    let fx = fixture().await;
    let outside = fx.env.dir.path().join("outside");
    let by_claude = build_at(&outside.join("claude/worktrees/a"));
    std::fs::create_dir_all(fx.work.join("repo/.git")).unwrap();
    symlink_dir(&outside.join("claude"), &fx.work.join("repo/.claude"));
    let by_worktrees = build_at(&outside.join("worktrees/b"));
    std::fs::create_dir_all(fx.work.join("other/.git")).unwrap();
    std::fs::create_dir_all(fx.work.join("other/.claude")).unwrap();
    symlink_dir(&outside.join("worktrees"), &fx.work.join("other/.claude/worktrees"));
    let by_work = build_at(&outside.join("work6/target"));
    std::fs::create_dir_all(fx.env.state.config.scratch_dir.join("6")).unwrap();
    symlink_dir(&outside.join("work6"), &fx.env.state.config.scratch_dir.join("6/work"));
    let by_topic = build_at(&outside.join("topic7/work/target"));
    symlink_dir(&outside.join("topic7"), &fx.env.state.config.scratch_dir.join("7"));
    let by_link = build_at(&outside.join("linked"));
    symlink_dir(&by_link, &fx.work.join("linked"));
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let all = [by_claude.as_path(), by_worktrees.as_path(), by_work.as_path(), by_topic.as_path(), by_link.as_path()];
    assert_eq!(survivors(&all), all, "{r:?}");
    assert_eq!(r.targets, 0, "{r:?}");
}

fn clone_with_work(fx: &Fx, at: &Path) {
    std::fs::create_dir_all(at).unwrap();
    git(at, &["init", "-q"]);
    std::fs::write(at.join("only.txt"), "only here\n").unwrap();
    git(at, &["add", "only.txt"]);
    git(at, &["commit", "-q", "-m", "unpushed"]);
    assert!(at.starts_with(&fx.work));
}

#[tokio::test]
async fn a_worktree_holding_another_worktree_or_a_repository_is_neither_removed_nor_asked_about() {
    let fx = fixture().await;
    std::fs::write(fx.main.join(".git/info/exclude"), "nested/\nvendor/\n").unwrap();
    let registered = worktree(&fx, "registered", false);
    let inner = worktree_at(&fx, "registered/nested/deep/inner", "inner", true);
    let ignored = worktree(&fx, "ignored", false);
    clone_with_work(&fx, &ignored.join("vendor/x/clone"));
    let old_registered = worktree(&fx, "old-registered", true);
    let old_inner = worktree_at(&fx, "old-registered/nested/x/y", "old-inner", false);
    let old_untracked = worktree(&fx, "old-untracked", true);
    clone_with_work(&fx, &old_untracked.join("scratch/clone"));
    old(&registered);
    old(&ignored);
    ancient(&old_registered);
    ancient(&old_untracked);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let all = [registered.as_path(), inner.as_path(), ignored.as_path(), old_registered.as_path(), old_inner.as_path(), old_untracked.as_path()];
    assert_eq!(survivors(&all), all, "{r:?}");
    assert!(ignored.join("vendor/x/clone/only.txt").exists());
    assert_eq!((r.worktrees, r.asked, r.errors), (0, 0, 0), "{r:?}");
    assert!(questions(&fx).await.is_empty());
}

#[tokio::test]
async fn answering_remove_is_refused_once_the_worktree_holds_a_repository() {
    let fx = fixture().await;
    std::fs::write(fx.main.join(".git/info/exclude"), "vendor/\n").unwrap();
    let (wt, id) = asked_about(&fx, "idea").await;
    clone_with_work(&fx, &wt.join("vendor/clone"));
    let (status, body) = answer(&fx, id, "remove").await;
    assert_eq!(status, 409, "{body}");
    assert!(wt.join("vendor/clone/only.txt").exists());
    assert_eq!(row(&fx, id).await.state, "open");
}

async fn asked_dirty(fx: &Fx, name: &str) -> (PathBuf, i64) {
    let wt = worktree(fx, name, true);
    std::fs::write(wt.join("a.txt"), "edited\n").unwrap();
    std::fs::create_dir_all(wt.join("drafts")).unwrap();
    std::fs::write(wt.join("drafts/one.md"), "one\n").unwrap();
    ancient(&wt);
    scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let id = questions(fx).await.last().unwrap().id;
    (wt, id)
}

#[tokio::test]
async fn answering_remove_after_the_uncommitted_files_changed_removes_nothing() {
    let fx = fixture().await;
    let changes: [(&str, &str, &str); 3] = [("edit", "a.txt", "edited again, longer\n"), ("add", "drafts/two.md", "two\n"), ("rewrite", "drafts/one.md", "new one\n")];
    let mut removed = Vec::new();
    for (name, file, content) in changes {
        let (wt, id) = asked_dirty(&fx, name).await;
        std::fs::write(wt.join(file), content).unwrap();
        let (status, body) = answer(&fx, id, "remove").await;
        assert_eq!(status, 200, "{body}");
        let line = row(&fx, id).await.closed_line.unwrap_or_default();
        if !wt.exists() || line != "not removed: the worktree changed since the question" {
            removed.push((name, line));
        }
    }
    assert!(removed.is_empty(), "{removed:?}");
}

#[tokio::test]
async fn answering_remove_on_unchanged_uncommitted_files_removes_the_worktree() {
    let fx = fixture().await;
    let (wt, id) = asked_dirty(&fx, "same").await;
    let (status, body) = answer(&fx, id, "remove").await;
    assert_eq!(status, 200, "{body}");
    assert!(!wt.exists(), "{:?}", row(&fx, id).await);
    assert_eq!(row(&fx, id).await.closed_line.as_deref(), Some("removed; branch same kept"));
}

#[tokio::test]
async fn the_question_says_how_much_would_be_lost() {
    let fx = fixture().await;
    let (_, id) = asked_dirty(&fx, "dirty").await;
    let text = row(&fx, id).await.text;
    assert!(text.contains("1 commit not in main, 1 not pushed"), "{text}");
    assert!(text.ends_with("Removing it would lose 2 uncommitted files. The branch stays in the repository with its 1 unpushed commit."), "{text}");
    let loose = worktree(&fx, "loose", false);
    git(&loose, &["checkout", "-q", "--detach"]);
    for (file, subject) in [("c.txt", "try the cache"), ("d.txt", "half a parser")] {
        std::fs::write(loose.join(file), "x\n").unwrap();
        git(&loose, &["add", file]);
        git(&loose, &["commit", "-q", "-m", subject]);
    }
    ancient(&loose);
    scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let text = questions(&fx).await.pop().unwrap().text;
    assert!(text.contains("Removing it would lose 0 uncommitted files and 2 commits on no branch ("), "{text}");
    assert!(text.contains("try the cache") && text.contains("half a parser") && text.ends_with("git would delete them after a while."), "{text}");
}

#[tokio::test]
async fn a_change_deep_in_the_files_or_in_the_history_counts_as_the_last_change() {
    let fx = fixture().await;
    let deep = |wt: &Path| {
        std::fs::create_dir_all(wt.join("src/deep")).unwrap();
        std::fs::write(wt.join("src/deep/x.rs"), "x\n").unwrap();
        git(wt, &["add", "src/deep/x.rs"]);
        git(wt, &["commit", "-q", "-m", "deep"]);
    };
    let tracked = worktree(&fx, "tracked", false);
    deep(&tracked);
    ancient(&tracked);
    age(&tracked.join("src/deep/x.rs"), 10 * 24);
    let merged = worktree(&fx, "merged", false);
    old(&merged);
    age(&merged.join("a.txt"), 2);
    let untracked = worktree(&fx, "untracked", true);
    std::fs::create_dir_all(untracked.join("notes/deep")).unwrap();
    std::fs::write(untracked.join("notes/deep/n.md"), "n\n").unwrap();
    ancient(&untracked);
    age(&untracked.join("notes/deep/n.md"), 2);
    let moved = worktree(&fx, "moved", false);
    let out = Command::new("git").arg("-C").arg(&moved).args(["-c", "user.name=t", "-c", "user.email=t@example.com", "checkout", "-q", "-b", "moved-now"]).output().unwrap();
    assert!(out.status.success());
    ancient(&moved);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!(
        (reason_of(&r, &tracked), reason_of(&r, &merged), reason_of(&r, &untracked), reason_of(&r, &moved), r.asked, r.worktrees),
        ("commits not merged into main".to_string(), "changed within 24 h".to_string(), "changed within 24 h".to_string(), "changed within 24 h".to_string(), 0, 0),
        "{r:?}"
    );
}

#[tokio::test]
async fn a_leftover_of_an_interrupted_removal_goes_at_the_next_pass() {
    let fx = fixture().await;
    let left = fx.work.join(".nier-removing-1700000000000-0");
    std::fs::create_dir_all(left.join("debug")).unwrap();
    std::fs::write(left.join("debug/big.bin"), vec![0u8; 4096]).unwrap();
    let held = fx.work.join(".nier-removing-1700000000001-1");
    std::fs::create_dir_all(&held).unwrap();
    let not_ours = fx.work.join("notes.nier-removing-soon");
    std::fs::create_dir_all(&not_ours).unwrap();
    let _running = sleep_in(&held);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!(!left.exists() && held.exists() && not_ours.exists(), "{r:?}");
}

#[tokio::test]
async fn a_cross_compiled_build_counts_as_the_last_use() {
    let fx = fixture().await;
    let by_deps = target(&fx, "target-deps", 5);
    let by_fingerprint = target(&fx, "target-fingerprint", 5);
    for (t, leaf) in [(&by_deps, "deps"), (&by_fingerprint, ".fingerprint")] {
        let dir = t.join("x86_64-unknown-linux-gnu/debug").join(leaf);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(t.join("x86_64-unknown-linux-gnu/debug/.fingerprint")).unwrap();
        age_tree(t, 5 * 24);
        age(&dir, 1);
    }
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!(by_deps.exists() && by_fingerprint.exists(), "{r:?}");
}

#[tokio::test]
async fn the_daily_sweep_logs_each_folder_it_removes_with_its_size() {
    let fx = fixture().await;
    let wt = worktree(&fx, "done", false);
    old(&wt);
    let stale = target(&fx, "target-old", 5);
    let (mut feed, guard) = capture();
    let dry = scratch_sweep::run(&fx.env.state, true).await.unwrap();
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    drop(guard);
    assert_eq!((dry.targets, dry.worktrees, r.targets, r.worktrees), (1, 1, 1, 1), "{r:?}");
    let lines: Vec<_> = feed.drain().into_iter().filter(|l| l.msg.ends_with(" removed")).collect();
    let mut got: Vec<_> = lines.iter().map(|l| (l.msg.as_str(), l.fields.contains_key("path"), l.fields.get("bytes").cloned())).collect();
    got.sort_by(|a, b| a.0.cmp(b.0));
    let bytes = |dir: &Path| r.entries.iter().find(|e| Path::new(&e.path) == dir).map(|e| json!(e.bytes));
    assert_eq!(got, vec![("build folder removed", true, bytes(&stale)), ("worktree removed", true, bytes(&wt))], "{lines:?}");
}

fn ignore(fx: &Fx, patterns: &str) {
    std::fs::write(fx.main.join(".git/info/exclude"), patterns).unwrap();
}

fn put(at: &Path, content: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, content).unwrap();
}

fn gitdir_of(wt: &Path) -> PathBuf {
    PathBuf::from(std::fs::read_to_string(wt.join(".git")).unwrap().strip_prefix("gitdir:").unwrap().trim())
}

const CHANGED: &str = "not removed: the worktree changed since the question";

async fn asked_now(fx: &Fx) -> i64 {
    scratch_sweep::run(&fx.env.state, false).await.unwrap();
    questions(fx).await.last().expect("a question").id
}

#[tokio::test]
async fn a_merged_worktree_with_ignored_files_stays_unless_they_can_be_rebuilt() {
    let fx = fixture().await;
    ignore(&fx, ".env\ndist/\nnode_modules/\ntarget/\n*.pyc\n.turbo/\n");
    let secret = worktree(&fx, "secret", false);
    put(&secret.join(".env"), "KEY=1\n");
    let built = worktree(&fx, "built", false);
    put(&built.join("dist/app.js"), "x\n");
    let rebuildable = worktree(&fx, "rebuildable", false);
    put(&rebuildable.join("web/node_modules/x/index.js"), "x\n");
    put(&rebuildable.join("pkg/__pycache__/a.pyc"), "x\n");
    put(&rebuildable.join(".turbo/log"), "x\n");
    put(&rebuildable.join("target/CACHEDIR.TAG"), TAG);
    put(&rebuildable.join("target/debug/x"), "x\n");
    for w in [&secret, &built, &rebuildable] {
        old(w);
    }
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!(secret.join(".env").exists() && built.join("dist/app.js").exists() && !rebuildable.exists(), "{r:?}");
    assert_eq!((reason_of(&r, &secret), reason_of(&r, &built)), ("ignored files".to_string(), "ignored files".to_string()), "{r:?}");
}

#[tokio::test]
async fn the_question_names_the_ignored_files_and_remove_refuses_once_one_changed() {
    let fx = fixture().await;
    ignore(&fx, ".env\ndata/\n*.log\n");
    let wt = worktree(&fx, "ignored", true);
    put(&wt.join(".env"), "KEY=1\n");
    put(&wt.join("data/deep/db.sqlite"), "rows\n");
    ancient(&wt);
    let id = asked_now(&fx).await;
    let text = row(&fx, id).await.text;
    put(&wt.join("data/deep/db.sqlite"), "many more rows\n");
    let (status, body) = answer(&fx, id, "remove").await;
    assert_eq!(status, 200, "{body}");
    assert!(wt.join("data/deep/db.sqlite").exists(), "removed: {text}");
    assert_eq!(row(&fx, id).await.closed_line.as_deref(), Some(CHANGED));
    assert!(text.contains(".env") && text.contains("data/") && text.contains("ignored"), "{text}");
    for n in 0..12 {
        put(&wt.join(format!("run{n:02}.log")), "x\n");
    }
    ancient(&wt);
    let text = row(&fx, asked_now(&fx).await).await.text;
    assert!(text.contains("and 4 more"), "{text}");
}

#[tokio::test]
async fn a_repository_git_status_does_not_show_keeps_the_worktree() {
    let fx = fixture().await;
    put(&fx.main.join("docs/readme.md"), "doc\n");
    git(&fx.main, &["add", "docs/readme.md"]);
    git(&fx.main, &["commit", "-q", "-m", "docs"]);
    git(&fx.main, &["push", "-q", "origin", "main"]);
    ignore(&fx, "node_modules/\n");
    let bare = worktree(&fx, "bare", false);
    std::fs::create_dir_all(bare.join("node_modules/x/mirror.git")).unwrap();
    git(&bare.join("node_modules/x/mirror.git"), &["init", "-q", "--bare"]);
    let inner = worktree(&fx, "inner", false);
    git(&inner.join("docs"), &["init", "-q"]);
    git(&inner.join("docs"), &["add", "readme.md"]);
    git(&inner.join("docs"), &["commit", "-q", "-m", "only here"]);
    old(&bare);
    old(&inner);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!(bare.exists() && inner.join("docs/.git").exists(), "{r:?}");
}

fn with_submodule(fx: &Fx) {
    let lib = fx.env.dir.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    git(&lib, &["init", "-q"]);
    put(&lib.join("lib.txt"), "lib\n");
    git(&lib, &["add", "lib.txt"]);
    git(&lib, &["commit", "-q", "-m", "lib"]);
    git(&fx.main, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", lib.to_str().unwrap(), "third/party/lib"]);
    git(&fx.main, &["commit", "-q", "-m", "add lib"]);
    git(&fx.main, &["push", "-q", "origin", "main"]);
}

fn submodule_worktree(fx: &Fx, name: &str, commit: bool) -> PathBuf {
    let wt = worktree(fx, name, commit);
    own_submodule(&wt);
    wt
}

fn own_submodule(wt: &Path) {
    git(wt, &["-c", "protocol.file.allow=always", "submodule", "update", "-q", "--init"]);
    put(&wt.join("third/party/lib/lib.txt"), "only in this worktree\n");
    git(&wt.join("third/party/lib"), &["commit", "-q", "-am", "only here"]);
    git(&wt.join("third/party/lib"), &["checkout", "-q", "HEAD~1"]);
}

#[tokio::test]
async fn a_merged_worktree_with_its_own_submodule_is_not_forced_out() {
    let fx = fixture().await;
    with_submodule(&fx);
    let wt = submodule_worktree(&fx, "sub", false);
    old(&wt);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!(wt.exists() && gitdir_of(&wt).join("modules/third/party/lib").exists(), "{r:?}");
}

#[tokio::test]
async fn answering_remove_is_refused_once_the_worktree_has_its_own_submodule() {
    let fx = fixture().await;
    with_submodule(&fx);
    let wt = worktree(&fx, "sub", true);
    ancient(&wt);
    let id = asked_now(&fx).await;
    own_submodule(&wt);
    let (status, body) = answer(&fx, id, "remove").await;
    assert!(wt.exists(), "{status} {body}");
    assert_eq!(status, 409, "{body}");
    assert_eq!(row(&fx, id).await.state, "open");
}

#[tokio::test]
async fn a_deinitialised_submodule_store_is_not_forced_out() {
    let fx = fixture().await;
    with_submodule(&fx);
    let merged = submodule_worktree(&fx, "gone", false);
    git(&merged, &["submodule", "deinit", "-f", "third/party/lib"]);
    old(&merged);
    let unmerged = worktree(&fx, "kept", true);
    ancient(&unmerged);
    let id = asked_now(&fx).await;
    assert!(merged.exists() && gitdir_of(&merged).join("modules/third/party/lib").exists());
    own_submodule(&unmerged);
    git(&unmerged, &["submodule", "deinit", "-f", "third/party/lib"]);
    let (status, body) = answer(&fx, id, "remove").await;
    assert!(gitdir_of(&unmerged).join("modules/third/party/lib").exists(), "{status} {body}");
    assert_eq!(status, 409, "{body}");
}

#[tokio::test]
async fn a_worktree_remove_would_always_refuse_is_not_asked_about() {
    let fx = fixture().await;
    with_submodule(&fx);
    let live = submodule_worktree(&fx, "live", true);
    let deinitialised = submodule_worktree(&fx, "deinitialised", true);
    git(&deinitialised, &["submodule", "deinit", "-f", "third/party/lib"]);
    ancient(&live);
    ancient(&deinitialised);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.asked, r.errors, questions(&fx).await.len()), (0, 0, 0), "{r:?}");
    for wt in [&live, &deinitialised] {
        assert_eq!(reason_of(&r, wt), "holds a submodule stored in its git folder", "{r:?}");
    }
}

fn tried_and_left(wt: &Path, branch: &str, subject: &str) {
    git(wt, &["checkout", "-q", "--detach"]);
    git(wt, &["commit", "-q", "--allow-empty", "-m", subject]);
    git(wt, &["checkout", "-q", branch]);
}

#[tokio::test]
async fn work_only_the_git_folder_remembers_keeps_a_merged_worktree() {
    let fx = fixture().await;
    let forgotten = worktree(&fx, "forgotten", false);
    tried_and_left(&forgotten, "forgotten", "only in the reflog");
    let merging = worktree(&fx, "merging", false);
    put(&gitdir_of(&merging).join("MERGE_HEAD"), &git_text(&merging, &["rev-parse", "HEAD"]));
    let rebasing = worktree(&fx, "rebasing", false);
    std::fs::create_dir_all(gitdir_of(&rebasing).join("rebase-merge")).unwrap();
    let assumed = worktree(&fx, "assumed", false);
    git(&assumed, &["update-index", "--assume-unchanged", "a.txt"]);
    put(&assumed.join("a.txt"), "local\n");
    let skipped = worktree(&fx, "skipped", false);
    git(&skipped, &["update-index", "--skip-worktree", "a.txt"]);
    put(&skipped.join("a.txt"), "local\n");
    let all = [&forgotten, &merging, &rebasing, &assumed, &skipped];
    for w in all {
        old(w);
    }
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let all: Vec<&Path> = all.iter().map(|p| p.as_path()).collect();
    assert_eq!(survivors(&all), all, "{r:?}");
}

#[tokio::test]
async fn the_question_names_what_only_the_git_folder_remembers() {
    let fx = fixture().await;
    let wt = worktree(&fx, "idea", true);
    tried_and_left(&wt, "idea", "tried and left");
    git(&wt, &["update-index", "--assume-unchanged", "a.txt"]);
    put(&wt.join("a.txt"), "local\n");
    std::fs::create_dir_all(gitdir_of(&wt).join("rebase-merge")).unwrap();
    ancient(&wt);
    let id = asked_now(&fx).await;
    let text = row(&fx, id).await.text;
    put(&wt.join("a.txt"), "local, and more\n");
    let (status, body) = answer(&fx, id, "remove").await;
    assert_eq!(status, 200, "{body}");
    assert!(wt.exists(), "removed: {text}");
    assert_eq!(row(&fx, id).await.closed_line.as_deref(), Some(CHANGED));
    assert!(text.contains("tried and left") && text.contains("a.txt") && text.contains("unfinished rebase"), "{text}");
}

#[tokio::test]
async fn a_build_folder_holding_a_repository_or_only_looking_like_a_profile_is_kept() {
    let fx = fixture().await;
    let cloned = target(&fx, "target-clone", 5);
    clone_with_work(&fx, &cloned.join("debug/vendor/clone"));
    let bare = target(&fx, "target-bare", 5);
    std::fs::create_dir_all(bare.join("tmp/mirror.git")).unwrap();
    git(&bare.join("tmp/mirror.git"), &["init", "-q", "--bare"]);
    let shared = fx.work.join("shared");
    cargo_marks(&shared);
    put(&shared.join("project/build/out.py"), "x\n");
    put(&shared.join("project/main.py"), "mine\n");
    let all = [&cloned, &bare, &shared];
    for d in all {
        age_tree(d, 100);
    }
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let all: Vec<&Path> = all.iter().map(|p| p.as_path()).collect();
    assert_eq!(survivors(&all), all, "{r:?}");
}

#[tokio::test]
async fn removing_a_worktree_leaves_what_git_knows_about_the_others() {
    let fx = fixture().await;
    let done = worktree(&fx, "done", false);
    let moved = worktree(&fx, "moved-away", true);
    let admin = gitdir_of(&moved);
    std::fs::rename(&moved, fx.env.dir.path().join("elsewhere")).unwrap();
    old(&done);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!(!done.exists() && admin.join("HEAD").exists(), "{r:?}");
}

#[tokio::test]
async fn a_checkout_that_is_not_a_linked_worktree_is_not_asked_about() {
    let fx = fixture().await;
    let origin = fx.env.dir.path().join("origin.git");
    let apart = fx.env.dir.path().join("apart.git");
    git(&fx.work, &["clone", "-q", &format!("--separate-git-dir={}", apart.display()), origin.to_str().unwrap(), "apart"]);
    let wt = fx.work.join("apart");
    put(&wt.join("b.txt"), "b\n");
    git(&wt, &["add", "b.txt"]);
    git(&wt, &["commit", "-q", "-m", "work"]);
    ancient(&wt);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.asked, questions(&fx).await.len()), (0, 0), "{r:?}");
}

#[tokio::test]
async fn removing_a_build_folder_does_not_change_when_its_worktree_last_changed() {
    let fx = fixture().await;
    ignore(&fx, "target/\n");
    let wt = worktree(&fx, "idea", true);
    let build = target(&fx, "idea/target", 30);
    ancient(&wt);
    let first = scratch_sweep::run_with(&fx.env.state, false, 0).await.unwrap();
    assert!(!build.exists(), "{first:?}");
    let r = scratch_sweep::run_with(&fx.env.state, false, 1).await.unwrap();
    assert_eq!((r.asked, reason_of(&r, &wt)), (1, String::new()), "{r:?}");
}

#[tokio::test]
async fn only_the_leftovers_nier_writes_at_the_top_of_a_work_folder_go() {
    let fx = fixture().await;
    let ours = fx.work.join(".nier-removing-1700000000000-0");
    let theirs = fx.work.join("data.nier-removing-2024");
    let nested = fx.work.join("repo/.nier-removing-1700000000000-0");
    let near = fx.work.join(".nier-removing-soon");
    for d in [&ours, &theirs, &nested, &near] {
        put(&d.join("debug/big.bin"), "x\n");
    }
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert!(theirs.exists() && nested.exists() && near.exists() && !ours.exists(), "{r:?}");
}

#[tokio::test]
async fn answering_remove_waits_for_a_running_pass() {
    use nier::services::low_disk::{self, Limits, Memory, Mode};
    let fx = fixture().await;
    let (wt, id) = asked_about(&fx, "idea").await;
    let (entered, inside) = tokio::sync::oneshot::channel::<()>();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let gate = std::sync::Mutex::new(Some((entered, released)));
    let live = || {
        let gate = gate.lock().unwrap().take();
        async move {
            if let Some((entered, released)) = gate {
                entered.send(()).unwrap();
                released.await.unwrap();
            }
            Ok(std::collections::BTreeSet::new())
        }
    };
    let mut memory = Memory::new(std::time::Instant::now());
    let pass = low_disk::pass_with(&fx.env.state, Mode::Size, &Limits::PROD, true, &mut memory, live, Path::new("/proc"));
    let remove = answer(&fx, id, "remove");
    tokio::pin!(pass, remove);
    tokio::select! {
        _ = &mut pass => panic!("the pass did not wait"),
        got = inside => got.unwrap(),
    }
    tokio::select! {
        got = &mut remove => panic!("answered while a pass was running: {got:?}"),
        _ = &mut pass => panic!("the pass did not wait"),
        _ = tokio::time::sleep(Duration::from_secs(3)) => {}
    }
    assert!(wt.exists());
    release.send(()).unwrap();
    let (answered, passed) = tokio::join!(remove, pass);
    passed.unwrap();
    assert_eq!(answered.0, 200, "{answered:?}");
    assert!(!wt.exists());
}

#[derive(Clone, Default)]
struct Journal(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Journal {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn every_removal_can_be_read_in_the_journal_with_its_full_path() {
    use nier::services::low_disk::{self, Limits, Memory, Mode};
    let fx = fixture().await;
    let (asked, id) = asked_about(&fx, "idea").await;
    let merged = worktree(&fx, "done", false);
    old(&merged);
    let stale = target(&fx, "target-old", 5);
    // An answered removal is logged under the path the question holds: the canonical one.
    let asked = nier::platform::dirs::canonical(&asked).unwrap();
    let journal = Journal::default();
    let writer = journal.clone();
    let second = tracing::Dispatch::new(tracing_subscriber::registry());
    let console = tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::new("nier=info")).with_ansi(false).with_writer(move || writer.clone()).finish();
    let guard = tracing::subscriber::set_default(console);
    scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let young = target(&fx, "target-young", 2);
    fx.env.disk.set_path(&fx.env.state.config.scratch_dir, 1, 0);
    let bounds = Limits { start: 1 << 40, stop: u64::MAX, urgent: 0, ..Limits::PROD };
    low_disk::pass_with(&fx.env.state, Mode::Low, &bounds, false, &mut Memory::new(std::time::Instant::now()), || std::future::ready(Ok(Default::default())), Path::new("/proc")).await.unwrap();
    assert_eq!(answer(&fx, id, "remove").await.0, 200);
    drop((guard, second));
    let text = String::from_utf8_lossy(&journal.0.lock().unwrap()).into_owned();
    for (dir, kind) in [(&merged, "worktree"), (&stale, "target"), (&young, "target"), (&asked, "worktree")] {
        assert!(!dir.exists(), "{}", dir.display());
        let path = format!("path={}", dir.display());
        let line = text.lines().find(|l| l.split_whitespace().any(|w| w == path));
        let line = line.unwrap_or_else(|| panic!("no line for {path} in:\n{text}"));
        assert!(line.contains(&format!("kind=\"{kind}\"")) && line.contains("bytes=") && line.contains("topic=5"), "{line}");
    }
}

#[tokio::test]
async fn private_refs_and_a_sequence_keep_a_merged_worktree() {
    let fx = fixture().await;
    git(&fx.main, &["update-ref", "refs/bisect/bad", "HEAD"]);
    let mut kept = Vec::new();
    for (name, private) in [("by-worktree", "refs/worktree/keep"), ("by-bisect", "refs/bisect/good-1"), ("by-rewritten", "refs/rewritten/onto")] {
        let wt = worktree(&fx, name, false);
        git(&wt, &["update-ref", private, "HEAD"]);
        kept.push(wt);
    }
    let sequence = worktree(&fx, "sequence", false);
    put(&gitdir_of(&sequence).join("sequencer/todo"), "pick abc later\n");
    kept.push(sequence);
    let plain = worktree(&fx, "plain", false);
    kept.iter().chain([&plain]).for_each(|wt| old(wt));
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    let kept: Vec<&Path> = kept.iter().map(|p| p.as_path()).collect();
    assert_eq!(survivors(&kept), kept, "{r:?}");
    assert!(!plain.exists(), "{r:?}");
}

#[tokio::test]
async fn the_question_names_private_refs_and_a_sequence() {
    let fx = fixture().await;
    let wt = worktree(&fx, "idea", true);
    git(&wt, &["update-ref", "refs/worktree/keep", "HEAD"]);
    put(&gitdir_of(&wt).join("sequencer/todo"), "pick abc later\n");
    ancient(&wt);
    let id = asked_now(&fx).await;
    let text = row(&fx, id).await.text;
    git(&wt, &["update-ref", "refs/worktree/keep", "HEAD~1"]);
    let (status, body) = answer(&fx, id, "remove").await;
    assert_eq!(status, 200, "{body}");
    assert!(wt.exists(), "removed: {text}");
    assert_eq!(row(&fx, id).await.closed_line.as_deref(), Some(CHANGED));
    assert!(text.contains("refs/worktree/keep") && text.contains("unfinished sequence"), "{text}");
}

#[tokio::test]
async fn a_locked_worktree_is_kept_without_a_question_or_an_error() {
    let fx = fixture().await;
    let (answered, id) = asked_about(&fx, "answered").await;
    let merged = worktree(&fx, "locked-merged", false);
    let unmerged = worktree(&fx, "locked-unmerged", true);
    for wt in [&answered, &merged, &unmerged] {
        git(&fx.main, &["worktree", "lock", wt.to_str().unwrap()]);
    }
    old(&merged);
    ancient(&unmerged);
    let r = scratch_sweep::run(&fx.env.state, false).await.unwrap();
    assert_eq!((r.worktrees, r.asked, r.errors), (0, 0, 0), "{r:?}");
    for wt in [&merged, &unmerged] {
        assert_eq!(reason_of(&r, wt), "is locked (git worktree lock)", "{r:?}");
    }
    let (status, body) = answer(&fx, id, "remove").await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(row(&fx, id).await.state, "open");
    assert!(answered.exists() && merged.exists() && unmerged.exists());
}

#[tokio::test]
async fn an_answered_remove_finishes_even_if_the_page_is_closed() {
    use nier::services::low_disk::{self, Limits, Memory, Mode};
    let fx = fixture().await;
    let (wt, id) = asked_about(&fx, "idea").await;
    let (entered, inside) = tokio::sync::oneshot::channel::<()>();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let gate = std::sync::Mutex::new(Some((entered, released)));
    let live = || {
        let gate = gate.lock().unwrap().take();
        async move {
            if let Some((entered, released)) = gate {
                entered.send(()).unwrap();
                released.await.unwrap();
            }
            Ok(std::collections::BTreeSet::new())
        }
    };
    let mut memory = Memory::new(std::time::Instant::now());
    let pass = low_disk::pass_with(&fx.env.state, Mode::Size, &Limits::PROD, true, &mut memory, live, Path::new("/proc"));
    tokio::pin!(pass);
    tokio::select! {
        _ = &mut pass => panic!("the pass did not wait"),
        got = inside => got.unwrap(),
    }
    let closed = tokio::time::timeout(Duration::from_secs(1), answer(&fx, id, "remove")).await;
    assert!(closed.is_err() && wt.exists(), "{closed:?}");
    release.send(()).unwrap();
    pass.await.unwrap();
    for _ in 0..200 {
        if row(&fx, id).await.state != "open" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!wt.exists(), "the removal was dropped with the request");
    assert_eq!(row(&fx, id).await.closed_line.as_deref(), Some("removed; branch idea kept"));
}
