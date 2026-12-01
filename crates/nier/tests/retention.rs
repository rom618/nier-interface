mod common;
use serde_json::json;
use std::time::{Duration, SystemTime};

fn age(path: &std::path::Path, days: u64) {
    let f = std::fs::File::open(path).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(days * 86_400)).unwrap();
}

async fn topic(env: &common::Env, name: &str) -> (i64, std::path::PathBuf) {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    (t["id"].as_i64().unwrap(), std::path::PathBuf::from(t["folder"].as_str().unwrap()))
}

#[tokio::test]
async fn uc_files_7_old_tmp_entries_go_young_stay_dry_run_deletes_nothing() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "scratchy").await;
    let tmp = folder.join("tmp");
    std::fs::write(tmp.join("old.txt"), "x").unwrap();
    std::fs::create_dir_all(tmp.join("dir")).unwrap();
    std::fs::write(tmp.join("dir/inner.txt"), "x").unwrap();
    std::fs::write(tmp.join("young.txt"), "x").unwrap();
    std::fs::write(folder.join("work/w.txt"), "x").unwrap();
    std::fs::write(folder.join("out/o.txt"), "x").unwrap();
    age(&tmp.join("old.txt"), 31);
    age(&tmp.join("young.txt"), 29);
    age(&tmp.join("dir/inner.txt"), 40);
    age(&tmp.join("dir"), 40);
    age(&folder.join("work/w.txt"), 90);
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
    assert!(folder.join("work/w.txt").exists() && folder.join("out/o.txt").exists());
    let (_, v) = env.call("POST", "/api/upkeep/retention", Some(json!({"dry_run": false}))).await;
    assert!(v["deletions"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_new_file_inside_an_old_directory_keeps_the_directory() {
    let env = common::env().await;
    let (_, folder) = topic(&env, "busy").await;
    let dir = folder.join("tmp/run");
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
    let (_, folder) = topic(&env, "links").await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("keep.txt"), "x").unwrap();
    age(&outside.path().join("keep.txt"), 90);
    std::os::unix::fs::symlink(outside.path(), folder.join("tmp/link")).unwrap();
    env.call("POST", "/api/upkeep/retention", Some(json!({"dry_run": false}))).await;
    assert!(outside.path().join("keep.txt").exists());
}

#[tokio::test]
async fn uc_files_8_archive_empties_tmp_and_keeps_in_and_out() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "shelved").await;
    std::fs::write(folder.join("tmp/scratch.txt"), "x").unwrap();
    std::fs::create_dir_all(folder.join("tmp/d")).unwrap();
    std::fs::write(folder.join("tmp/d/a"), "x").unwrap();
    std::fs::write(folder.join("in/given.txt"), "x").unwrap();
    std::fs::write(folder.join("out/delivered.txt"), "x").unwrap();
    let (s, _) = env.call("POST", &format!("/api/topics/{id}/archive"), None).await;
    assert_eq!(s, 200);
    assert_eq!(std::fs::read_dir(folder.join("tmp")).unwrap().count(), 0);
    assert!(folder.join("tmp").is_dir());
    assert!(folder.join("in/given.txt").exists() && folder.join("out/delivered.txt").exists());
}

#[tokio::test]
async fn an_archived_topic_with_late_tmp_files_is_cleaned_by_the_daily_run() {
    let env = common::env().await;
    let (id, folder) = topic(&env, "late").await;
    env.call("POST", &format!("/api/topics/{id}/archive"), None).await;
    std::fs::write(folder.join("tmp/late.txt"), "x").unwrap();
    let (_, v) = env.call("POST", "/api/upkeep/retention", Some(json!({"dry_run": false}))).await;
    assert_eq!(v["deletions"][0]["path"], "tmp/late.txt");
    assert!(!folder.join("tmp/late.txt").exists());
}
