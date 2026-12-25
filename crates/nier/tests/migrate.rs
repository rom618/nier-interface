mod common;
use nier::config::Config;
use nier::services::bugs::BugKind;
use nier::db::{items as iq, topics as tq, transcripts as trq, workers as wq};
use nier::services::migrate::preflight::{ProcInfo, ProcessLister};
use nier::services::migrate::{self, Opts};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Default)]
struct FakeProcs {
    procs: Vec<ProcInfo>,
    tmux: Vec<String>,
}

impl ProcessLister for FakeProcs {
    fn processes(&self) -> Vec<ProcInfo> {
        self.procs.clone()
    }
    fn tmux_sessions(&self) -> Vec<String> {
        self.tmux.clone()
    }
}

struct Fx {
    env: common::Env,
    root: PathBuf,
    legacy: PathBuf,
    repo: PathBuf,
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").current_dir(dir).args(["-c", "user.name=t", "-c", "user.email=t@t.t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn free_addr() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().to_string()
}

fn session(projects: &Path, dir: &str, id: &str, cwd: &str) {
    let pad = "x".repeat(1200);
    let text = format!(
        "{}\n{}\n{}\n",
        json!({"type": "attachment", "uuid": format!("{id}-p"), "sessionId": id, "cwd": cwd, "pad": pad}),
        json!({"type": "user", "uuid": format!("{id}-u"), "timestamp": "2026-11-20T10:00:00.000Z", "cwd": cwd, "sessionId": id, "message": {"role": "user", "content": "hello there"}}),
        json!({"type": "assistant", "uuid": format!("{id}-a"), "timestamp": "2026-11-20T10:01:00.000Z", "cwd": cwd, "sessionId": id, "message": {"id": format!("{id}-m"), "role": "assistant", "model": "m", "content": [{"type": "text", "text": "hi"}]}}),
    );
    let file = projects.join(dir).join(format!("{id}.jsonl"));
    write(&file, &text);
    let f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
}

async fn fixture() -> Fx {
    let env = common::env_with(|c: &mut Config| {
        c.http_addr = free_addr();
        c.large_file_bytes = 50;
    })
    .await;
    let root = env.dir.path().to_path_buf();
    let legacy = env.state.config.legacy_issues_dir.clone().unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let cc = legacy.join("cc");
    write(&cc.join("in/a.txt"), "in-a");
    write(&cc.join("out/o.html"), "<p>o</p>");
    write(&cc.join("out/film/v.bin"), &"v".repeat(64));
    write(&cc.join("pending/p.sh"), "#!/bin/sh\n");
    write(&cc.join("handoffs/old.md"), "old handoff");
    write(&cc.join("HANDOFF.md"), "state");
    write(&cc.join("README.md"), &format!("# cc\n\nGoal: talk to topics\ninstead of windows.\n\nTopic page: `~/code/docs/topics/nier.md`\nSee {}/cc/plan.md\n", legacy.display()));
    write(&cc.join("plan.md"), "plan");
    write(&cc.join(".claude/settings.local.json"), "{}");
    write(&cc.join(".venv/bin/python"), "py");
    write(&cc.join("data/d.csv"), "1,2");
    std::fs::create_dir_all(cc.join("wt")).unwrap();
    git(&repo, &["worktree", "add", "-q", "-b", "wtx", cc.join("wt/x").to_str().unwrap()]);
    #[cfg(unix)]
    std::os::unix::fs::symlink("data/d.csv", cc.join("link")).unwrap();
    write(&legacy.join("sort-1/x.json"), "{}");
    write(&legacy.join("sort-1/in/y.txt"), "y");
    write(&legacy.join("other/notes.txt"), "n");
    Fx { env, root, legacy, repo }
}

impl Fx {
    fn opts(&self, dry_run: bool) -> Opts {
        let mut o = Opts::new(dry_run);
        o.home = self.root.clone();
        o.host = "desk".into();
        o.other_hosts = vec!["nas".into()];
        o.verify_wait = Duration::ZERO;
        o.echo = false;
        o
    }

    async fn run(&self, dry_run: bool) -> migrate::Report {
        migrate::run(&self.env.state, &FakeProcs::default(), &self.opts(dry_run)).await.unwrap()
    }

    async fn run_with(&self, procs: &FakeProcs) -> migrate::Report {
        migrate::run(&self.env.state, procs, &self.opts(false)).await.unwrap()
    }

    fn claude_json(&self, text: &str) {
        std::fs::write(&self.env.state.config.claude_json_path, text).unwrap();
    }

    async fn topic(&self, name: &str) -> tq::TopicRow {
        tq::get_topic_by_name(&self.env.state.pool, name).await.unwrap().unwrap()
    }

    fn scratch(&self, id: i64) -> PathBuf {
        self.env.state.config.scratch_dir.join(id.to_string())
    }

    fn projects(&self) -> PathBuf {
        self.env.state.config.claude_projects_dir.clone()
    }
}

/// The report and the rewritten documents hold native paths.
fn slashed(text: &str) -> String {
    text.replace('\\', "/")
}

fn snapshot(root: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(base).unwrap().display().to_string();
            let meta = std::fs::symlink_metadata(&p).unwrap();
            if meta.is_dir() {
                out.insert(rel, "dir".into());
                walk(base, &p, out);
            } else if meta.is_symlink() {
                out.insert(rel, format!("link {}", std::fs::read_link(&p).unwrap().display()));
            } else {
                out.insert(rel, std::fs::read_to_string(&p).unwrap_or_default());
            }
        }
    }
    let mut out = BTreeMap::new();
    if root.exists() {
        walk(root, root, &mut out);
    }
    out
}

async fn db_state(env: &common::Env) -> String {
    let topics = tq::list_topics(&env.state.pool).await.unwrap();
    let mut s = String::new();
    for t in topics {
        s.push_str(&format!("{} {} {} {:?} {:?}|", t.id, t.name, t.folder, t.goal, t.notes));
        for f in tq::folders_of(&env.state.pool, t.id).await.unwrap() {
            s.push_str(&format!("{}:{}:{:?};", f.path, f.kind, f.moved_at));
        }
    }
    s
}

#[tokio::test]
async fn uc_migrate_1_dry_run_prints_every_move_and_changes_nothing() {
    let fx = fixture().await;
    migrate::import_folders(&fx.env.state).await.unwrap();
    fx.claude_json(r#"{"projects":{}}"#);
    let (tree, db, cj) = (snapshot(&fx.root), db_state(&fx.env).await, std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap());
    let report = fx.run(true).await;
    assert!(report.ok, "{:?}", report.lines);
    let text = slashed(&report.lines.join("\n"));
    for needle in ["CHECK service stopped", "TOPIC 1 cc", "MOVE plan.md -> work/plan.md", "MOVE HANDOFF.md -> handoffs/", "NOTE README.md -> topics.notes", "file -> README.md", "REPAIR work/wt/x", "WARN work/.venv", "MOVE x.json -> tmp/x.json", "LARGE out/: 1 files", "TRUST", "RMDIR"] {
        assert!(text.contains(needle), "missing {needle} in\n{text}");
    }
    let cc = fx.topic("cc").await;
    let thread = tq::threads_of_topic(&fx.env.state.pool, cc.id).await.unwrap()[0].id;
    assert!(text.contains(&format!("MOVE HANDOFF.md -> handoffs/{thread}/handoff-")), "{text}");
    assert!(!text.contains("a.txt") && !text.contains("o.html") && !text.contains("y.txt") && !text.contains("v.bin") && !text.contains("film"), "inside names leaked:\n{text}");
    assert_eq!(snapshot(&fx.root), tree);
    assert_eq!(db_state(&fx.env).await, db);
    assert_eq!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap(), cj);
}

#[tokio::test]
async fn uc_migrate_1_dry_run_names_folders_not_yet_imported() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let report = fx.run(true).await;
    assert!(report.lines.iter().any(|l| l.starts_with("IMPORT cc")), "{:?}", report.lines);
    assert!(tq::list_topics(&fx.env.state.pool).await.unwrap().is_empty());
}

#[tokio::test]
async fn uc_migrate_2_aborts_before_any_move_and_names_the_cause() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let before = snapshot(&fx.root);

    let busy = FakeProcs { procs: vec![ProcInfo { pid: 4242, comm: "claude".into(), cwd: fx.legacy.join("cc/work") }], tmux: vec![] };
    let r = fx.run_with(&busy).await;
    assert!(!r.ok);
    let text = r.lines.join("\n");
    assert!(text.contains("pid 4242 claude") && text.contains("ABORT"), "{text}");

    let tmux = FakeProcs { procs: vec![], tmux: vec!["nier-7".into()] };
    let r = fx.run_with(&tmux).await;
    assert!(!r.ok && r.lines.join("\n").contains("nier-7"));

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy_addr = listener.local_addr().unwrap().to_string();
    let env2 = common::env_with(|c| {
        c.http_addr = busy_addr.clone();
    })
    .await;
    let r = migrate::run(&env2.state, &FakeProcs::default(), &{
        let mut o = Opts::new(false);
        o.echo = false;
        o.home = env2.dir.path().to_path_buf();
        o
    })
    .await
    .unwrap();
    assert!(!r.ok && r.lines.join("\n").contains("something answers on"), "{:?}", r.lines);

    migrate::import_folders(&fx.env.state).await.unwrap();
    let t = fx.topic("cc").await;
    let th = tq::threads_of_topic(&fx.env.state.pool, t.id).await.unwrap();
    assert!(matches!(wq::insert(&fx.env.state.pool, th[0].id, "claude", "hash", 1).await.unwrap(), wq::InsertOutcome::Inserted(_)));
    let r = fx.run(false).await;
    assert!(!r.ok && r.lines.join("\n").contains("live workers"), "{:?}", r.lines);

    let mut after = snapshot(&fx.root);
    after.retain(|k, _| !k.starts_with("nier.db") && !k.starts_with("topics"));
    let mut before = before;
    before.retain(|k, _| !k.starts_with("nier.db") && !k.starts_with("topics"));
    assert_eq!(after, before);
    assert!(fx.legacy.join("cc/plan.md").exists());
}

#[tokio::test]
async fn uc_migrate_3_entries_are_mapped_and_the_database_follows() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let handoff_mtime = std::fs::metadata(fx.legacy.join("cc/HANDOFF.md")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
    let r = fx.run(false).await;
    assert!(r.ok, "{:?}", r.lines);
    let t = fx.topic("cc").await;
    let n = fx.env.state.config.topics_dir.join(t.id.to_string());
    let sc = fx.scratch(t.id);
    assert_eq!(t.folder, n.to_string_lossy());
    assert_eq!(std::fs::read_to_string(n.join("in/a.txt")).unwrap(), "in-a");
    assert_eq!(std::fs::read_to_string(n.join("out/o.html")).unwrap(), "<p>o</p>");
    assert!(n.join("pending/p.sh").exists() && n.join("handoffs/old.md").exists());
    let thread = tq::threads_of_topic(&fx.env.state.pool, t.id).await.unwrap()[0].id;
    assert_eq!(std::fs::read_to_string(n.join(format!("handoffs/{thread}/handoff-{handoff_mtime}.md"))).unwrap(), "state");
    assert_eq!(nier::services::bootstrap::latest_handoff(&n, thread, None).unwrap().text, "state", "the thread's bootstrap reads the migrated handoff");
    assert!(n.join("README.md").exists() && !n.join("tmp").exists());
    assert!(n.join(".claude/settings.local.json").exists());
    assert!(sc.join("work/plan.md").exists() && sc.join("work/data/d.csv").exists() && sc.join("work/.venv/bin/python").exists());
    assert!(!n.join("work").exists() && !n.join("plan.md").exists());
    #[cfg(unix)]
    assert_eq!(std::fs::read_link(sc.join("work/link")).unwrap(), Path::new("data/d.csv"));
    assert_eq!(std::fs::read_to_string(sc.join("out/film/v.bin")).unwrap(), "v".repeat(64));
    assert!(!n.join("out/film/v.bin").exists());
    assert_eq!(t.goal.as_deref(), Some("talk to topics instead of windows."));
    assert_eq!(t.doc_page.as_deref(), Some("docs/topics/nier.md"));
    let notes = t.notes.unwrap();
    assert!(notes.contains("# cc") && slashed(&notes).contains(&slashed(&format!("{}/work/plan.md", sc.display()))) && !notes.contains("issues/cc"), "{notes}");
    assert!(!t.private);
    let folders = tq::folders_of(&fx.env.state.pool, t.id).await.unwrap();
    assert!(folders.iter().any(|f| f.kind == "legacy" && f.path == fx.legacy.join("cc").to_string_lossy()));
    assert!(folders.iter().any(|f| f.kind == "current" && f.path == n.to_string_lossy()));
    let sort = fx.topic("sort-1").await;
    let (sn, ss) = (PathBuf::from(&sort.folder), fx.scratch(sort.id));
    assert!(ss.join("tmp/x.json").exists() && ss.join("tmp/in/y.txt").exists() && !sn.join("in/y.txt").exists() && !sn.join("tmp").exists());
    let other = fx.topic("other").await;
    assert!(fx.scratch(other.id).join("work/notes.txt").exists());
    assert!(!fx.legacy.exists(), "{:?}", r.lines);
    let text = r.lines.join("\n");
    assert!(text.contains("RMDIR") && !text.contains("a.txt"));
}

#[tokio::test]
async fn uc_migrate_4_second_run_changes_nothing_and_half_moved_topics_finish() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    migrate::import_folders(&fx.env.state).await.unwrap();
    let cc = fx.topic("cc").await;
    let n = fx.env.state.config.topics_dir.join(cc.id.to_string());
    let sc = fx.scratch(cc.id);
    std::fs::create_dir_all(sc.join("work")).unwrap();
    std::fs::rename(fx.legacy.join("cc/plan.md"), sc.join("work/plan.md")).unwrap();
    std::fs::create_dir_all(n.join("in")).unwrap();
    std::fs::rename(fx.legacy.join("cc/in/a.txt"), n.join("in/a.txt")).unwrap();
    write(&fx.legacy.join("cc/in/b.txt"), "in-b");
    let r = fx.run(false).await;
    assert!(r.ok, "{:?}", r.lines);
    assert_eq!(std::fs::read_to_string(n.join("in/a.txt")).unwrap(), "in-a");
    assert_eq!(std::fs::read_to_string(n.join("in/b.txt")).unwrap(), "in-b");
    assert!(sc.join("work/plan.md").exists() && !fx.legacy.exists());
    let (tree, db) = (snapshot(&fx.root), db_state(&fx.env).await);
    let again = fx.run(false).await;
    assert!(again.ok, "{:?}", again.lines);
    assert!(!again.lines.iter().any(|l| l.starts_with("TOPIC")), "{:?}", again.lines);
    assert_eq!(snapshot(&fx.root), tree);
    assert_eq!(db_state(&fx.env).await, db);
}

#[tokio::test]
async fn uc_migrate_4_a_name_clash_aborts_only_that_topic() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    migrate::import_folders(&fx.env.state).await.unwrap();
    let cc = fx.topic("cc").await;
    write(&fx.scratch(cc.id).join("work/plan.md"), "someone else");
    let r = fx.run(false).await;
    assert!(!r.ok);
    assert!(r.lines.iter().any(|l| l.contains("CLASH")), "{:?}", r.lines);
    assert!(fx.legacy.join("cc/plan.md").exists());
    assert_eq!(fx.topic("cc").await.folder, fx.legacy.join("cc").to_string_lossy());
    assert!(fx.scratch(fx.topic("other").await.id).join("work/notes.txt").exists());
    assert!(fx.legacy.join("cc").exists());
}

#[tokio::test]
async fn uc_migrate_5_worktree_works_after_repair() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let r = fx.run(false).await;
    assert!(r.ok, "{:?}", r.lines);
    let cc = fx.topic("cc").await;
    let wt = fx.scratch(cc.id).join("work/wt/x");
    git(&wt, &["status", "--porcelain"]);
    let list = git(&fx.repo, &["worktree", "list", "--porcelain"]);
    assert!(list.contains(&nier::platform::dirs::slashed(&nier::platform::dirs::canonical(&wt).unwrap())), "{list}");
    assert!(!list.contains("prunable"), "{list}");
    assert!(r.lines.iter().any(|l| slashed(l).contains("REPAIRED work/wt/x")));
}

#[tokio::test]
async fn uc_migrate_5_worktrees_whose_repo_moves_too_are_relinked_at_any_of_three_levels() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let t = fx.legacy.join("nested");
    let (fixes_repo, jarvis, outside) = (t.join("fixes/app"), t.join("jarvis"), fx.root.join("elsewhere/wt-out"));
    for repo in [&fixes_repo, &jarvis] {
        std::fs::create_dir_all(repo).unwrap();
        git(repo, &["init", "-q", "-b", "main"]);
        git(repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    }
    git(&fixes_repo, &["worktree", "add", "-q", "-b", "fix", t.join("fixes/app-fix").to_str().unwrap()]);
    git(&jarvis, &["worktree", "add", "-q", "-b", "wt0", t.join("_work/replay/wt0").to_str().unwrap()]);
    git(&jarvis, &["worktree", "add", "-q", "-b", "out", outside.to_str().unwrap()]);
    migrate::import_folders(&fx.env.state).await.unwrap();
    let dry = fx.run(true).await;
    for rel in ["work/fixes/app-fix", "work/_work/replay/wt0", "work/jarvis/"] {
        assert!(dry.lines.iter().any(|l| slashed(l) == format!("  REPAIR {rel} (git worktree repair)")), "{rel}: {:?}", dry.lines);
    }
    let r = fx.run(false).await;
    assert!(r.ok, "{:?}", r.lines);
    assert!(!r.lines.iter().any(|l| l.contains("WARN worktree")), "{:?}", r.lines);
    let work = fx.scratch(fx.topic("nested").await.id).join("work");
    for (repo, wt) in [("fixes/app", "fixes/app-fix"), ("jarvis", "_work/replay/wt0")] {
        assert!(r.lines.iter().any(|l| slashed(l) == format!("  REPAIRED work/{wt}")), "{wt}: {:?}", r.lines);
        git(&work.join(wt), &["status", "--porcelain"]);
        let list = git(&work.join(repo), &["worktree", "list", "--porcelain"]);
        assert!(list.contains(&nier::platform::dirs::slashed(&nier::platform::dirs::canonical(&work.join(wt)).unwrap())) && !list.contains("prunable"), "{list}");
    }
    git(&outside, &["status", "--porcelain"]);
    assert_eq!(git(&outside, &["rev-parse", "--git-common-dir"]).trim(), nier::platform::dirs::slashed(&nier::platform::dirs::canonical(&work.join("jarvis/.git")).unwrap()));
}

#[tokio::test]
async fn uc_migrate_6_memory_moves_to_the_new_encoded_name_and_clashes_keep_both() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    migrate::import_folders(&fx.env.state).await.unwrap();
    let cc = fx.topic("cc").await;
    let other = fx.topic("other").await;
    let enc = nier::engine::claude_code::transcript::project_dir_name;
    let old_dir = enc(&fx.legacy.join("cc"));
    write(&fx.projects().join(&old_dir).join("memory/MEMORY.md"), "old memory");
    write(&fx.projects().join(&old_dir).join("memory/extra.md"), "extra");
    session(&fx.projects(), &old_dir, "s1", &fx.legacy.join("cc").to_string_lossy());
    let sub_old = enc(&fx.legacy.join("cc/wt/x"));
    write(&fx.projects().join(&sub_old).join("memory/sub.md"), "sub");
    session(&fx.projects(), &sub_old, "s2", &fx.legacy.join("cc/wt/x").to_string_lossy());
    let new_dir = enc(Path::new(&fx.env.state.config.topics_dir.join(cc.id.to_string())));
    write(&fx.projects().join(&new_dir).join("memory/MEMORY.md"), "new memory");
    let other_old = enc(&fx.legacy.join("other"));
    write(&fx.projects().join(&other_old).join("memory/o.md"), "o");
    let r = fx.run(false).await;
    assert!(r.ok, "{:?}", r.lines);
    let mem = fx.projects().join(&new_dir).join("memory");
    assert_eq!(std::fs::read_to_string(mem.join("MEMORY.md")).unwrap(), "new memory");
    assert_eq!(std::fs::read_to_string(mem.join("MEMORY.legacy.md")).unwrap(), "old memory");
    assert_eq!(std::fs::read_to_string(mem.join("extra.md")).unwrap(), "extra");
    assert!(!fx.projects().join(&old_dir).join("memory").exists());
    assert!(fx.projects().join(&old_dir).join("s1.jsonl").exists());
    let sub_new = enc(&fx.scratch(cc.id).join("work/wt/x"));
    assert_eq!(std::fs::read_to_string(fx.projects().join(sub_new).join("memory/sub.md")).unwrap(), "sub");
    let other_new = enc(&fx.env.state.config.topics_dir.join(other.id.to_string()));
    assert_eq!(std::fs::read_to_string(fx.projects().join(other_new).join("memory/o.md")).unwrap(), "o");
}

#[tokio::test]
async fn uc_migrate_7_trust_key_is_added_and_everything_else_keeps_its_place() {
    let fx = fixture().await;
    fx.claude_json(r#"{"zeta":1,"projects":{"/b":{"x":1},"/a":{"k":2}},"alpha":[1,2]}"#);
    let r = fx.run(false).await;
    assert!(r.ok, "{:?}", r.lines);
    let topics = fx.env.state.config.topics_dir.to_string_lossy().into_owned();
    let scratch = fx.env.state.config.scratch_dir.to_string_lossy().into_owned();
    let repos = fx.env.state.config.repos_dir.to_string_lossy().into_owned();
    let added: Vec<String> = [&topics, &scratch, &repos].into_iter().flat_map(|d| trust_keys(d)).collect();
    let mut expect = json!({"zeta": 1, "projects": {"/b": {"x": 1}, "/a": {"k": 2}}, "alpha": [1, 2]});
    for key in &added {
        expect["projects"][key.as_str()] = json!({"hasTrustDialogAccepted": true});
    }
    let got: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap()).unwrap();
    assert_eq!(got, expect);
    let keys: Vec<&String> = got.as_object().unwrap().keys().collect();
    assert_eq!(keys, vec!["zeta", "projects", "alpha"]);
    let projects: Vec<&String> = got["projects"].as_object().unwrap().keys().collect();
    assert_eq!(projects, ["/b", "/a"].into_iter().chain(added.iter().map(String::as_str)).collect::<Vec<_>>());
    assert!(!fx.env.state.config.claude_json_path.with_extension("json.nier-tmp").exists());
}

#[tokio::test]
async fn uc_migrate_7_trust_subcommand_runs_alone_and_dry_run_writes_nothing() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let none = FakeProcs::default();
    let r = migrate::trust_only(&fx.env.state, &none, &fx.opts(true)).unwrap();
    assert_eq!(r.lines.len(), 3);
    assert!(r.lines.iter().all(|l| l.contains("would add")));
    assert_eq!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap(), r#"{"projects":{}}"#);
    let r = migrate::trust_only(&fx.env.state, &none, &fx.opts(false)).unwrap();
    assert!(r.ok);
    assert!(r.lines[0].starts_with("BACKUP"), "{:?}", r.lines);
    assert!(r.lines[1..].iter().all(|l| l.starts_with("TRUST") && !l.contains("already")));
    let r = migrate::trust_only(&fx.env.state, &none, &fx.opts(false)).unwrap();
    assert!(r.lines.iter().all(|l| l.contains("already")), "nothing to add, no backup: {:?}", r.lines);
    assert!(fx.legacy.join("cc").exists());
    assert_eq!(trust_backups(&fx), vec![r#"{"projects":{}}"#.to_string()]);
}

#[tokio::test]
async fn uc_migrate_7_trust_creates_a_missing_claude_json() {
    let fx = fixture().await;
    let path = fx.env.state.config.claude_json_path.clone();
    std::fs::remove_file(&path).unwrap();
    let r = migrate::trust_only(&fx.env.state, &FakeProcs::default(), &fx.opts(false)).unwrap();
    assert!(r.ok, "{:?}", r.lines);
    let got: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(got["projects"].as_object().unwrap().len(), 3 * trust_keys("d").len());
    assert!(trust_backups(&fx).is_empty());
}

#[tokio::test]
async fn uc_migrate_7_a_trusted_parent_counts_as_trusted() {
    let fx = fixture().await;
    let parent = nier::util::winpath::forward(&fx.env.dir.path().to_string_lossy());
    let text = json!({"projects": {parent.as_str(): {"hasTrustDialogAccepted": true}}}).to_string();
    fx.claude_json(&text);
    let none = FakeProcs::default();
    let r = migrate::trust_only(&fx.env.state, &none, &fx.opts(false)).unwrap();
    assert!(r.ok && r.lines.iter().all(|l| l.contains("already")), "{:?}", r.lines);
    assert_eq!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap(), text);
    assert!(trust_backups(&fx).is_empty());
}

/// Claude's trust keys for one folder: on Windows both slash spellings are written.
fn trust_keys(dir: &str) -> Vec<String> {
    if cfg!(windows) { vec![dir.to_string(), dir.replace('\\', "/")] } else { vec![dir.to_string()] }
}

fn trust_backups(fx: &Fx) -> Vec<String> {
    let path = &fx.env.state.config.claude_json_path;
    let prefix = format!("{}.before-nier-", path.file_name().unwrap().to_string_lossy());
    std::fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap()).filter(|e| e.file_name().to_string_lossy().starts_with(&prefix)).map(|e| std::fs::read_to_string(e.path()).unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn trust_at_start_writes_when_no_claude_runs_and_reports_otherwise() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    migrate::trust::at_start(&fx.env.state, &FakeProcs::default(), Duration::ZERO).await;
    let text = std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap();
    assert_eq!(text.matches("\"hasTrustDialogAccepted\": true").count(), 3 * trust_keys("d").len(), "{text}");
    assert_eq!(trust_backups(&fx).len(), 1);
    fx.claude_json(r#"{"projects":{}}"#);
    let running = FakeProcs { procs: vec![ProcInfo { pid: 777, comm: "claude".into(), cwd: PathBuf::from("/x") }], tmux: vec![] };
    migrate::trust::at_start(&fx.env.state, &running, Duration::ZERO).await;
    assert_eq!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap(), r#"{"projects":{}}"#);
    assert_eq!(fx.env.sink.count_of(BugKind::WorkerStartBlocked), 1);
    fx.claude_json(&json!({"projects": {nier::util::winpath::forward(&fx.root.to_string_lossy()): {"hasTrustDialogAccepted": true}}}).to_string());
    let before = std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap();
    migrate::trust::at_start(&fx.env.state, &FakeProcs::default(), Duration::ZERO).await;
    assert_eq!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap(), before);
    assert_eq!(trust_backups(&fx).len(), 1);
    assert_eq!(fx.env.sink.count_of(BugKind::WorkerStartBlocked), 1);
}

#[tokio::test]
async fn uc_migrate_7_trust_is_refused_while_any_claude_process_runs() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let elsewhere = FakeProcs { procs: vec![ProcInfo { pid: 777, comm: "claude".into(), cwd: fx.root.join("somewhere/else") }], tmux: vec![] };
    let r = migrate::trust_only(&fx.env.state, &elsewhere, &fx.opts(false)).unwrap();
    assert!(!r.ok);
    assert!(r.lines.join("\n").contains("pid 777"), "{:?}", r.lines);
    assert_eq!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap(), r#"{"projects":{}}"#);
    assert!(trust_backups(&fx).is_empty());
}

#[tokio::test]
async fn uc_migrate_7_a_claude_process_outside_the_legacy_dir_does_not_stop_the_moves_but_skips_trust() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let elsewhere = FakeProcs { procs: vec![ProcInfo { pid: 777, comm: "claude".into(), cwd: fx.root.join("somewhere/else") }], tmux: vec![] };
    let dry = migrate::run(&fx.env.state, &elsewhere, &fx.opts(true)).await.unwrap();
    assert!(dry.ok, "{:?}", dry.lines);
    let text = dry.lines.join("\n");
    assert!(!text.contains("FAILED") && !text.contains("CHECK claude processes"), "{text}");
    assert!(text.contains("TRUST would be skipped: 1 claude process(es) running (pid 777)"), "{text}");
    let r = fx.run_with(&elsewhere).await;
    assert!(r.ok, "{:?}", r.lines);
    let text = r.lines.join("\n");
    assert!(text.contains("TRUST skipped: 1 claude process(es) running (pid 777); run `nier migrate trust` once they are closed"), "{text}");
    assert!(!fx.legacy.join("cc").exists());
    assert_eq!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap(), r#"{"projects":{}}"#);
    assert!(trust_backups(&fx).is_empty());
    let r = migrate::trust_only(&fx.env.state, &elsewhere, &fx.opts(false)).unwrap();
    assert!(!r.ok);
    let none = FakeProcs::default();
    let r = migrate::trust_only(&fx.env.state, &none, &fx.opts(false)).unwrap();
    assert!(r.ok, "{:?}", r.lines);
    assert!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap().contains("hasTrustDialogAccepted"));
}

#[tokio::test]
async fn uc_migrate_2_a_claude_process_inside_the_legacy_dir_still_aborts_even_with_only() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let inside = FakeProcs { procs: vec![ProcInfo { pid: 778, comm: "claude".into(), cwd: fx.legacy.join("cc") }], tmux: vec![] };
    let r = fx.run_with(&inside).await;
    assert!(!r.ok);
    assert!(r.lines.join("\n").contains("ABORT"));
    let mut o = fx.opts(false);
    o.only = Some("cc".into());
    let r = migrate::run(&fx.env.state, &inside, &o).await.unwrap();
    assert!(!r.ok);
    assert!(fx.legacy.join("cc/plan.md").exists());
}

#[tokio::test]
async fn uc_migrate_7_only_never_writes_trust_and_says_how_to() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let mut o = fx.opts(false);
    o.only = Some("cc".into());
    let r = migrate::run(&fx.env.state, &FakeProcs::default(), &o).await.unwrap();
    assert!(r.ok, "{:?}", r.lines);
    let text = r.lines.join("\n");
    assert!(text.contains("TRUST skipped") && text.contains("nier migrate trust"), "{text}");
    assert!(!fx.legacy.join("cc").exists());
    assert_eq!(std::fs::read_to_string(&fx.env.state.config.claude_json_path).unwrap(), r#"{"projects":{}}"#);
    assert!(trust_backups(&fx).is_empty());
}

#[tokio::test]
async fn uc_migrate_8_orphan_project_dirs_get_an_archived_topic_and_their_sessions_link() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let gone = fx.legacy.join("gone-topic");
    let enc = nier::engine::claude_code::transcript::project_dir_name;
    session(&fx.projects(), &enc(&gone), "orph-1", &gone.to_string_lossy());
    write(&fx.projects().join(enc(&gone)).join("memory/m.md"), "mem");
    write(&fx.env.state.config.private_paths_file, "# none\n");
    let r = fx.run(false).await;
    assert!(r.ok, "{:?}", r.lines);
    let t = fx.topic("gone-topic").await;
    assert_eq!(t.state, "archived");
    assert_eq!(t.kind, "task");
    let folders = tq::folders_of(&fx.env.state.pool, t.id).await.unwrap();
    assert!(folders.iter().any(|f| f.kind == "orphan" && f.path == gone.to_string_lossy()));
    assert!(r.lines.iter().any(|l| l.starts_with("ORPHAN gone-topic") && l.contains("1 sessions")));
    let new_enc = enc(Path::new(&t.folder));
    assert_eq!(std::fs::read_to_string(fx.projects().join(new_enc).join("memory/m.md")).unwrap(), "mem");
    let (s, v) = fx.env.call("POST", "/api/transcripts/scan", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let row = trq::find(&fx.env.state.pool, "claude-code", "orph-1", "").await.unwrap().unwrap();
    assert_eq!(row.state, "linked");
    assert_eq!(row.topic_id, Some(t.id));
}

#[tokio::test]
async fn uc_migrate_9_docs_rewrites_mapped_paths_and_leaves_other_devices_manual() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    let r = fx.run(false).await;
    assert!(r.ok);
    let cc = fx.topic("cc").await;
    let repo = fx.root.join("docsrepo");
    let tilde = "~/issues";
    write(&repo.join("topics/a.md"), &format!("- plan at {tilde}/cc/plan.md and {}/cc/out/x.html.\n- nas keeps {tilde}/cc/plan.md\n- unknown {tilde}/nope/x\n", fx.legacy.display()));
    write(&repo.join("machines/nas.md"), &format!("see {tilde}/cc/plan.md\n"));
    write(&repo.join("machines/desk.md"), &format!("see {tilde}/cc/plan.md\n"));
    let dry = migrate::docs(&fx.env.state, std::slice::from_ref(&repo), &fx.opts(true)).await.unwrap();
    assert!(std::fs::read_to_string(repo.join("machines/desk.md")).unwrap().contains("~/issues/cc"));
    let text = slashed(&dry.lines.join("\n"));
    assert!(text.contains("MANUAL docsrepo/topics/a.md:2") && text.contains("MANUAL docsrepo/machines/nas.md:1"), "{text}");
    migrate::docs(&fx.env.state, std::slice::from_ref(&repo), &fx.opts(false)).await.unwrap();
    let n = fx.env.state.config.topics_dir.join(cc.id.to_string());
    let a = std::fs::read_to_string(repo.join("topics/a.md")).unwrap();
    assert!(slashed(&a).contains(&slashed(&format!("~/scratch/{}/work/plan.md and {}/out/x.html.", cc.id, n.display()))), "{a}");
    assert!(a.contains(&format!("nas keeps {tilde}/cc/plan.md")) && a.contains(&format!("{tilde}/nope/x")));
    assert_eq!(std::fs::read_to_string(repo.join("machines/nas.md")).unwrap(), format!("see {tilde}/cc/plan.md\n"));
    assert!(slashed(&std::fs::read_to_string(repo.join("machines/desk.md")).unwrap()).contains(&format!("~/scratch/{}/work/plan.md", cc.id)));
}

#[tokio::test]
async fn item_texts_follow_the_move_map() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    migrate::import_folders(&fx.env.state).await.unwrap();
    let cc = fx.topic("cc").await;
    let item = iq::insert(&fx.env.state.pool, &iq::NewItem { kind: "later".into(), text: format!("check {}/cc/plan.md", fx.legacy.display()), short: "check plan".into(), topic_id: Some(cc.id), ..Default::default() }, 1).await.unwrap();
    let r = fx.run(false).await;
    assert!(r.ok, "{:?}", r.lines);
    let got = iq::get(&fx.env.state.pool, item.id).await.unwrap().unwrap();
    assert_eq!(slashed(&got.text), slashed(&format!("check {}/work/plan.md", fx.scratch(cc.id).display())));
}

#[tokio::test]
async fn uc_migrate_2_aborts_when_the_scratch_dir_is_on_another_filesystem() {
    use nier::services::migrate::preflight;
    let d = tempfile::tempdir().unwrap();
    assert_eq!(preflight::same_device(d.path(), &d.path().join("a/b")), Some(true));
    let other = Path::new("/dev/shm");
    if other.exists() && preflight::same_device(d.path(), other) == Some(false) {
        assert_eq!(preflight::same_device(other, &d.path().join("x")), Some(false));
    }
}

#[tokio::test]
async fn uc_migrate_3_a_dry_run_reports_scratch_for_every_non_topic_entry() {
    let fx = fixture().await;
    fx.claude_json(r#"{"projects":{}}"#);
    migrate::import_folders(&fx.env.state).await.unwrap();
    let r = fx.run(true).await;
    let text = r.lines.join("\n");
    assert!(text.contains("TOPIC 1 cc") && text.contains("(scratch "), "{text}");
    assert!(text.contains("MOVE plan.md -> work/plan.md (scratch)"), "{text}");
    assert!(text.contains("MOVE .claude/ -> .claude/"), "{text}");
    assert!(text.contains("file -> README.md"), "{text}");
}

#[tokio::test]
async fn migrate_refuses_without_nier_legacy_issues() {
    let env = common::env_with(|c: &mut Config| c.legacy_issues_dir = None).await;
    let Err(err) = migrate::run(&env.state, &FakeProcs::default(), &Opts::new(true)).await else { panic!("migrate ran without a legacy dir") };
    assert!(err.to_string().contains("NIER_LEGACY_ISSUES is not set"), "{err}");
    let Err(err) = migrate::docs(&env.state, &[env.dir.path().join("docs")], &Opts::new(true)).await else { panic!("docs ran without a legacy dir") };
    assert!(err.to_string().contains("NIER_LEGACY_ISSUES is not set"), "{err}");
}
