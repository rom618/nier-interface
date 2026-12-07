mod common;
use serde_json::json;
use std::time::{Duration, SystemTime};

fn age(path: &std::path::Path, days: u64) {
    let f = std::fs::File::open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(days * 86_400)).unwrap();
}

async fn topic(env: &common::Env, name: &str) -> (i64, std::path::PathBuf, std::path::PathBuf) {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    (id, std::path::PathBuf::from(t["folder"].as_str().unwrap()), nier::services::topic_files::scratch_dir(&env.state.config, id))
}

#[tokio::test]
async fn uc_files_7_old_tmp_entries_go_young_stay_dry_run_deletes_nothing() {
    let env = common::env().await;
    let (id, folder, scratch) = topic(&env, "scratchy").await;
    let tmp = scratch.join("tmp");
    std::fs::write(tmp.join("old.txt"), "x").unwrap();
    std::fs::create_dir_all(tmp.join("dir")).unwrap();
    std::fs::write(tmp.join("dir/inner.txt"), "x").unwrap();
    std::fs::write(tmp.join("young.txt"), "x").unwrap();
    std::fs::write(scratch.join("work/w.txt"), "x").unwrap();
    std::fs::write(scratch.join("out/big.bin"), "x").unwrap();
    std::fs::write(folder.join("out/o.txt"), "x").unwrap();
    age(&tmp.join("old.txt"), 31);
    age(&tmp.join("young.txt"), 29);
    age(&tmp.join("dir/inner.txt"), 40);
    age(&tmp.join("dir"), 40);
    age(&scratch.join("work/w.txt"), 90);
    age(&scratch.join("out/big.bin"), 90);
    age(&folder.join("out/o.txt"), 90);

    let (s, v) = env.call("POST", "/api/upkeep/retention", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["dry_run"], true);
    let paths: Vec<_> = v["deletions"].as_array().unwrap().iter().map(|d| (d["topic_id"].as_i64().unwrap(), d["path"].as_str().unwrap().to_string(), d["age_days"].as_i64().unwrap())).collect();
    assert_eq!(paths, vec![(id, "tmp/dir".to_string(), 40), (id, "tmp/old.txt".to_string(), 31)]);
    assert!(tmp.join("old.txt").exists() && tmp.join("dir/inner.txt").exists());

    let (_, v) = env.call("POST", "/api/upkeep/retention", Some(json!({"dry_run": false}))).await;
    assert_eq!(v["deletions"].as_array().unwrap().len(), 2);
    assert!(!tmp.join("old.txt").exists() && !tmp.join("dir").exists());
    assert!(tmp.join("young.txt").exists());
    assert!(scratch.join("work/w.txt").exists() && scratch.join("out/big.bin").exists() && folder.join("out/o.txt").exists());
    let (_, v) = env.call("POST", "/api/upkeep/retention", Some(json!({"dry_run": false}))).await;
    assert!(v["deletions"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_new_file_inside_an_old_directory_keeps_the_directory() {
    let env = common::env().await;
    let (_, _folder, scratch) = topic(&env, "busy").await;
    let dir = scratch.join("tmp/run");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old"), "x").unwrap();
    std::fs::write(dir.join("fresh"), "x").unwrap();
    age(&dir.join("old"), 50);
    age(&dir, 50);
    let (_, v) = env.call("POST", "/api/upkeep/retention", None).await;
    assert!(v["deletions"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn retention_never_follows_a_symlink_out_of_tmp() {
    let env = common::env().await;
    let (_, _folder, scratch) = topic(&env, "links").await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("keep.txt"), "x").unwrap();
    age(&outside.path().join("keep.txt"), 90);
    std::os::unix::fs::symlink(outside.path(), scratch.join("tmp/link")).unwrap();
    env.call("POST", "/api/upkeep/retention", Some(json!({"dry_run": false}))).await;
    assert!(outside.path().join("keep.txt").exists());
}

fn trashed(scratch: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(rd) = std::fs::read_dir(scratch.join("trash")) else { return Vec::new() };
    rd.map(|e| e.unwrap().path()).collect()
}

#[tokio::test]
async fn uc_files_8_archive_moves_tmp_to_the_trash_and_keeps_in_and_out() {
    let env = common::env().await;
    let (id, folder, scratch) = topic(&env, "shelved").await;
    std::fs::write(scratch.join("tmp/scratch.txt"), "x").unwrap();
    std::fs::create_dir_all(scratch.join("tmp/d")).unwrap();
    std::fs::write(scratch.join("tmp/d/a"), "x").unwrap();
    std::fs::write(scratch.join("work/keep.txt"), "x").unwrap();
    std::fs::write(folder.join("in/given.txt"), "x").unwrap();
    std::fs::write(folder.join("out/delivered.txt"), "x").unwrap();
    let (s, _) = env.call("POST", &format!("/api/topics/{id}/archive"), None).await;
    assert_eq!(s, 200);
    assert_eq!(std::fs::read_dir(scratch.join("tmp")).unwrap().count(), 0);
    assert!(scratch.join("tmp").is_dir() && scratch.join("work/keep.txt").exists());
    assert!(folder.join("in/given.txt").exists() && folder.join("out/delivered.txt").exists());
    let bins = trashed(&scratch);
    assert_eq!(bins.len(), 1, "{bins:?}");
    assert!(bins[0].file_name().unwrap().to_string_lossy().starts_with("tmp-"));
    assert!(bins[0].join("scratch.txt").exists() && bins[0].join("d/a").exists());
    env.call("POST", "/api/upkeep/retention", Some(json!({"dry_run": false}))).await;
    assert!(bins[0].join("scratch.txt").exists(), "retention leaves the trash alone");
}

#[tokio::test]
async fn archive_is_refused_while_a_worker_of_the_topic_is_busy() {
    let env = common::env().await;
    let (id, _folder, scratch) = topic(&env, "working").await;
    let (_, t) = env.call("GET", "/api/topics", None).await;
    let thread = t.as_array().unwrap().iter().find(|x| x["id"] == id).unwrap()["threads"][0]["id"].as_i64().unwrap();
    std::fs::write(scratch.join("tmp/live.txt"), "x").unwrap();
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.state.workers.get(thread).unwrap().status.lock().unwrap().working = true;
    let (s, v) = env.call("POST", &format!("/api/topics/{id}/archive"), None).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("busy"), "{v}");
    let err = nier::services::topic_change::apply(&env.state, id, nier::services::topic_change::Change::Archive, "rom", None, true).await.unwrap_err();
    assert!(matches!(err, nier::error::ServiceError::Conflict(_)));
    assert!(scratch.join("tmp/live.txt").exists() && trashed(&scratch).is_empty());
    assert!(env.state.workers.get(thread).is_some());
    let (_, t) = env.call("GET", "/api/topics", None).await;
    assert_eq!(t.as_array().unwrap().iter().find(|x| x["id"] == id).unwrap()["state"], "active");
}

#[tokio::test]
async fn an_archived_topic_with_late_tmp_files_is_cleaned_by_the_daily_run() {
    let env = common::env().await;
    let (id, _folder, scratch) = topic(&env, "late").await;
    env.call("POST", &format!("/api/topics/{id}/archive"), None).await;
    std::fs::write(scratch.join("tmp/late.txt"), "x").unwrap();
    let (_, v) = env.call("POST", "/api/upkeep/retention", Some(json!({"dry_run": false}))).await;
    assert_eq!(v["deletions"][0]["path"], "tmp/late.txt");
    assert!(!scratch.join("tmp/late.txt").exists());
}
