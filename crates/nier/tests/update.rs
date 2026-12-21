use axum::Router;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;
use nier::services::update::{self, Options, Outcome, Phase};
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone)]
struct Fake {
    latest: Arc<Mutex<serde_json::Value>>,
    tarball: Arc<Mutex<Vec<u8>>>,
    stale: Arc<Mutex<(Vec<u8>, u32)>>,
    served: Arc<Mutex<u32>>,
    health_build: Arc<Mutex<String>>,
    delivering: Arc<Mutex<u64>>,
}

async fn latest_json(State(f): State<Fake>) -> impl IntoResponse {
    let v = f.latest.lock().unwrap().clone();
    ([(header::CONTENT_TYPE, "application/json")], v.to_string())
}

async fn tarball(State(f): State<Fake>) -> impl IntoResponse {
    *f.served.lock().unwrap() += 1;
    let mut stale = f.stale.lock().unwrap();
    if stale.1 > 0 {
        stale.1 -= 1;
        return stale.0.clone();
    }
    f.tarball.lock().unwrap().clone()
}

async fn health(State(f): State<Fake>) -> impl IntoResponse {
    let b = f.health_build.lock().unwrap().clone();
    let d = *f.delivering.lock().unwrap();
    ([(header::CONTENT_TYPE, "application/json")], serde_json::json!({"ok": true, "build": b, "delivering": d}).to_string())
}

fn make_tarball(work: &Path, build: &str) -> Vec<u8> {
    let src = work.join(format!("src-{build}"));
    std::fs::create_dir_all(src.join("web")).unwrap();
    std::fs::write(src.join("nier"), format!("binary {build}")).unwrap();
    std::fs::write(src.join("nier-client"), format!("client {build}")).unwrap();
    std::fs::write(src.join("web/index.html"), "x").unwrap();
    std::fs::write(src.join("BUILD"), build).unwrap();
    let out = work.join(format!("{build}.tar.gz"));
    let status = std::process::Command::new("tar").arg("-czf").arg(&out).arg("-C").arg(&src).arg(".").status().unwrap();
    assert!(status.success());
    std::fs::read(out).unwrap()
}

struct Setup {
    _work: tempfile::TempDir,
    dir: PathBuf,
    calls: PathBuf,
    fake: Fake,
    opts: Options,
}

async fn setup(new_build: &str, running: &str, health_build: &str) -> Setup {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let work = tempfile::tempdir().unwrap();
    let bytes = make_tarball(work.path(), new_build);
    let sum = hex::encode(Sha256::digest(&bytes));
    let fake = Fake {
        latest: Arc::new(Mutex::new(serde_json::json!({"build": new_build, "commit": "c0ffee", "subject": "a change", "sha256": sum, "committed_at": nier::build_time() + 1000}))),
        tarball: Arc::new(Mutex::new(bytes)),
        stale: Arc::new(Mutex::new((Vec::new(), 0))),
        served: Arc::new(Mutex::new(0)),
        health_build: Arc::new(Mutex::new(health_build.to_string())),
        delivering: Arc::new(Mutex::new(0)),
    };
    let app = Router::new().route("/latest.json", get(latest_json)).route("/nier-linux-x86_64.tar.gz", get(tarball)).route("/api/health", get(health)).with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let calls = work.path().join("systemctl-calls");
    let script = work.path().join("systemctl");
    std::fs::write(&script, format!("#!/bin/sh\necho \"$(date +%s%N) $@\" >> {}\n", calls.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let dir = work.path().join("lib");
    std::fs::create_dir_all(dir.join("releases")).unwrap();
    let opts = Options {
        url: format!("http://{addr}"),
        dir: dir.clone(),
        current_build: running.to_string(),
        current_time: nier::build_time(),
        systemctl: script.to_string_lossy().into_owned(),
        health_url: format!("http://{addr}/api/health"),
        health_wait: Duration::from_millis(1500),
        health_every: Duration::from_millis(100),
        drain_wait: Duration::from_millis(500),
        retry_delay: Duration::from_millis(50),
    };
    Setup { _work: work, dir, calls, fake, opts }
}

fn call_lines(calls: &Path) -> Vec<(u128, String)> {
    std::fs::read_to_string(calls)
        .unwrap()
        .lines()
        .map(|l| {
            let (t, rest) = l.split_once(' ').unwrap();
            (t.parse().unwrap(), rest.to_string())
        })
        .collect()
}

fn systemctl_args(calls: &Path) -> Vec<String> {
    call_lines(calls).into_iter().map(|(_, a)| a).collect()
}

fn restart_times(calls: &Path) -> Vec<u128> {
    call_lines(calls).into_iter().filter(|(_, a)| a == "--user restart nier").map(|(t, _)| t).collect()
}

fn nanos() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
}

fn old_release(dir: &Path, name: &str, age: u64) {
    let p = dir.join("releases").join(name);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("nier"), name).unwrap();
    let t = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(age);
    std::fs::File::open(&p).unwrap().set_modified(t).unwrap();
}

fn releases(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir.join("releases")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn link(dir: &Path) -> Option<PathBuf> {
    std::fs::read_link(dir.join("current")).ok()
}

#[tokio::test]
async fn uc_update_1_apply_switches_current_installs_the_client_and_keeps_three_releases() {
    let s = setup("newbuild0001", "old4", "newbuild0001").await;
    for (i, n) in ["old1", "old2", "old3", "old4"].iter().enumerate() {
        old_release(&s.dir, n, 1000 + i as u64);
    }
    std::os::unix::fs::symlink("releases/old4", s.dir.join("current")).unwrap();
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/newbuild0001"));
    assert_eq!(std::fs::read_to_string(s.dir.join("current/nier")).unwrap(), "binary newbuild0001");
    assert_eq!(std::fs::read_to_string(s.dir.join("nier-client")).unwrap(), "client newbuild0001");
    assert!(std::fs::metadata(s.dir.join("nier-client")).unwrap().permissions().mode() & 0o111 != 0);
    assert_eq!(releases(&s.dir), ["newbuild0001", "old3", "old4"]);
    assert_eq!(restart_times(&s.calls).len(), 1);
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.build.as_str()), (Phase::Done, "newbuild0001"));
    assert!(!s.dir.join("releases/newbuild0001.tmp").exists());
    assert!(!s.dir.join("nier-linux-x86_64.tar.gz.part").exists());
}

#[tokio::test]
async fn uc_update_2_a_bad_checksum_changes_nothing() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    std::os::unix::fs::symlink("releases/old1", s.dir.join("current")).unwrap();
    s.fake.latest.lock().unwrap()["sha256"] = serde_json::json!("0".repeat(64));
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert!(err.to_string().contains("sha256"), "{err}");
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/old1"));
    assert_eq!(releases(&s.dir), ["old1"]);
    assert!(!s.calls.exists());
    assert!(!s.dir.join("nier-client").exists());
    assert!(!s.dir.join("nier-linux-x86_64.tar.gz.part").exists());
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.step.as_str()), (Phase::Failed, "verify"));
    assert!(st.error.unwrap().contains("sha256"));
}

#[tokio::test]
async fn uc_update_3_health_that_never_reaches_the_new_build_rolls_back() {
    let s = setup("newbuild0001", "old1", "old1").await;
    old_release(&s.dir, "old1", 1000);
    std::os::unix::fs::symlink("releases/old1", s.dir.join("current")).unwrap();
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert!(err.to_string().contains("health"), "{err}");
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/old1"));
    assert_eq!(std::fs::read_to_string(&s.calls).unwrap().lines().count(), 4);
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.build.as_str(), st.step.as_str()), (Phase::RolledBack, "newbuild0001", "health"));
    assert!(st.error.is_some());
}

#[tokio::test]
async fn uc_update_8_the_systemd_reload_comes_before_each_restart() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    std::os::unix::fs::symlink("releases/old1", s.dir.join("current")).unwrap();
    update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(systemctl_args(&s.calls), ["--user daemon-reload", "--user restart nier"]);
}

#[tokio::test]
async fn uc_update_4_the_running_build_is_a_no_op() {
    let s = setup("samebuild001", "samebuild001", "samebuild001").await;
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Unchanged);
    assert!(releases(&s.dir).is_empty());
    assert!(!s.calls.exists());
    assert_eq!(update::read_state(&s.dir), None);
}

#[tokio::test]
async fn an_older_commit_is_not_offered_and_apply_downloads_nothing() {
    let s = setup("oldercommit1", "running0001", "running0001").await;
    s.fake.latest.lock().unwrap()["committed_at"] = serde_json::json!(nier::build_time() - 1000);
    assert!(!update::check(&s.opts.url, "running0001", s.opts.current_time).await.unwrap().available);
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Unchanged);
    assert_eq!(*s.fake.served.lock().unwrap(), 0);
    assert!(releases(&s.dir).is_empty());
    assert!(!s.calls.exists());
}

#[tokio::test]
async fn a_manifest_without_a_commit_time_is_not_offered() {
    let s = setup("notimebuild01", "running0001", "running0001").await;
    s.fake.latest.lock().unwrap().as_object_mut().unwrap().remove("committed_at");
    assert!(!update::check(&s.opts.url, "running0001", s.opts.current_time).await.unwrap().available);
    assert_eq!(update::apply(&s.opts, &|_| {}).await.unwrap(), Outcome::Unchanged);
    assert_eq!(*s.fake.served.lock().unwrap(), 0);
}

#[tokio::test]
async fn uc_update_5_waits_for_deliveries_before_restarting() {
    let mut s = setup("newbuild0001", "old1", "newbuild0001").await;
    s.opts.drain_wait = Duration::from_secs(3);
    old_release(&s.dir, "old1", 1000);
    std::os::unix::fs::symlink("releases/old1", s.dir.join("current")).unwrap();
    *s.fake.delivering.lock().unwrap() = 1;
    let counter = s.fake.delivering.clone();
    let cleared = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(600)).await;
        *counter.lock().unwrap() = 0;
        nanos()
    });
    let dir = s.dir.clone();
    let seen = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        link(&dir)
    });
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(seen.await.unwrap(), Some(PathBuf::from("releases/old1")));
    let cleared_at = cleared.await.unwrap();
    let times = restart_times(&s.calls);
    assert_eq!(times.len(), 1);
    assert!(times[0] >= cleared_at - 50_000_000, "restarted {} ns before the deliveries ended", cleared_at - times[0]);
}

#[tokio::test]
async fn uc_update_6_a_delivery_that_never_ends_does_not_block_the_update() {
    let mut s = setup("newbuild0001", "old1", "newbuild0001").await;
    s.opts.drain_wait = Duration::from_millis(300);
    old_release(&s.dir, "old1", 1000);
    std::os::unix::fs::symlink("releases/old1", s.dir.join("current")).unwrap();
    *s.fake.delivering.lock().unwrap() = 1;
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(restart_times(&s.calls).len(), 1);
    assert_eq!(update::read_state(&s.dir).unwrap().state, Phase::Done);
}

#[tokio::test]
async fn check_reports_the_latest_build_and_whether_it_differs() {
    let s = setup("newbuild0001", "old1", "old1").await;
    let c = update::check(&s.opts.url, "old1", s.opts.current_time).await.unwrap();
    assert!(c.available);
    assert_eq!(c.latest.build, "newbuild0001");
    assert_eq!(c.latest.subject, "a change");
    assert!(!update::check(&s.opts.url, "newbuild0001", s.opts.current_time).await.unwrap().available);
}

#[tokio::test]
async fn uc_update_9_a_stale_tarball_right_after_a_release_is_downloaded_again() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    std::os::unix::fs::symlink("releases/old1", s.dir.join("current")).unwrap();
    *s.fake.stale.lock().unwrap() = (make_tarball(s._work.path(), "oldbuild0000"), 1);
    let out = update::apply(&s.opts, &|_| {}).await.unwrap();
    assert_eq!(out, Outcome::Updated { build: "newbuild0001".into() });
    assert_eq!(*s.fake.served.lock().unwrap(), 2);
    assert_eq!(std::fs::read_to_string(s.dir.join("current/nier")).unwrap(), "binary newbuild0001");
    assert_eq!(update::read_state(&s.dir).unwrap().state, Phase::Done);
}

#[tokio::test]
async fn uc_update_9_a_tarball_that_stays_stale_fails_after_the_retries_and_installs_nothing() {
    let s = setup("newbuild0001", "old1", "newbuild0001").await;
    old_release(&s.dir, "old1", 1000);
    std::os::unix::fs::symlink("releases/old1", s.dir.join("current")).unwrap();
    *s.fake.stale.lock().unwrap() = (make_tarball(s._work.path(), "oldbuild0000"), u32::MAX);
    let err = update::apply(&s.opts, &|_| {}).await.unwrap_err();
    assert!(err.to_string().starts_with("verify: sha256 mismatch: expected "), "{err}");
    assert_eq!(*s.fake.served.lock().unwrap(), 1 + update::STALE_RETRIES);
    assert_eq!(link(&s.dir).unwrap(), Path::new("releases/old1"));
    assert_eq!(releases(&s.dir), ["old1"]);
    assert!(!s.calls.exists());
    assert!(!s.dir.join("nier-linux-x86_64.tar.gz.part").exists());
    let st = update::read_state(&s.dir).unwrap();
    assert_eq!((st.state, st.step.as_str()), (Phase::Failed, "verify"));
}
