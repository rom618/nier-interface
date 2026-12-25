mod common;
use serde_json::json;
use std::path::PathBuf;

async fn topic(env: &common::Env, name: &str) -> (i64, PathBuf, PathBuf) {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    let id = t["id"].as_i64().unwrap();
    (id, PathBuf::from(t["folder"].as_str().unwrap()), nier::services::topic_files::scratch_dir(&env.state.config, id))
}

fn blob(path: &std::path::Path, n: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![7u8; n]).unwrap();
}

#[tokio::test]
async fn uc_files_13_large_files_leave_the_topic_folder_for_scratch_and_dry_run_moves_nothing() {
    let env = common::env_with(|c| c.large_file_bytes = 100).await;
    let (id, folder, scratch) = topic(&env, "heavy").await;
    blob(&folder.join("out/video/clip.mp4"), 150);
    blob(&folder.join("out/small.txt"), 99);
    blob(&folder.join("pending/data.bin"), 100);
    blob(&folder.join("handoffs/huge.md"), 120);
    blob(&folder.join("in/given.zip"), 500);
    blob(&folder.join(".claude/big.log"), 500);
    blob(&folder.join("out/tool/node_modules/dep.node"), 500);
    blob(&folder.join("out/tool/target/release/app"), 500);
    blob(&folder.join("out/tool/.git/objects/pack.pack"), 500);
    blob(&folder.join("out/tool/.venv/lib/x.so"), 500);
    let (s, v) = env.call("POST", "/api/upkeep/large", None).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["dry_run"], true);
    let got: Vec<(i64, &str, i64, &str)> = v["moves"].as_array().unwrap().iter().map(|m| (m["topic_id"].as_i64().unwrap(), m["path"].as_str().unwrap(), m["size"].as_i64().unwrap(), m["to"].as_str().unwrap())).collect();
    assert_eq!(got, vec![(id, "out/video/clip.mp4", 150, "scratch-out/video/clip.mp4")]);
    assert!(folder.join("out/video/clip.mp4").exists() && !scratch.join("out/video/clip.mp4").exists());

    let (s, v) = env.call("POST", "/api/upkeep/large", Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["moved"].as_i64(), v["bytes"].as_i64()), (Some(1), Some(150)));
    assert_eq!(std::fs::read(scratch.join("out/video/clip.mp4")).unwrap().len(), 150);
    assert!(!folder.join("out/video/clip.mp4").exists());
    assert!(folder.join("pending/data.bin").exists() && folder.join("handoffs/huge.md").exists());
    assert!(folder.join("out/small.txt").exists() && folder.join("in/given.zip").exists() && folder.join(".claude/big.log").exists());
    for p in ["out/tool/node_modules/dep.node", "out/tool/target/release/app", "out/tool/.git/objects/pack.pack", "out/tool/.venv/lib/x.so"] {
        assert!(folder.join(p).exists(), "{p} stays");
    }
    let (_, again) = env.call("POST", "/api/upkeep/large", Some(json!({"dry_run": false}))).await;
    assert!(again["moves"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn large_files_never_follow_symlinks_and_never_overwrite() {
    let env = common::env_with(|c| c.large_file_bytes = 100).await;
    let (_, folder, scratch) = topic(&env, "links").await;
    let outside = tempfile::tempdir().unwrap();
    blob(&outside.path().join("big.bin"), 500);
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path().join("big.bin"), folder.join("out/link.bin")).unwrap();
    common::symlink_dir(outside.path(), &folder.join("out/dirlink"));
    blob(&folder.join("out/dup.bin"), 200);
    blob(&scratch.join("out/dup.bin"), 3);
    let (_, v) = env.call("POST", "/api/upkeep/large", Some(json!({"dry_run": false}))).await;
    let moves = v["moves"].as_array().unwrap();
    assert_eq!(moves.len(), 1, "{v}");
    assert_eq!(moves[0]["status"], "skipped: target exists");
    assert_eq!(v["moved"], 0);
    assert_eq!(std::fs::read(scratch.join("out/dup.bin")).unwrap().len(), 3);
    assert_eq!(std::fs::read(folder.join("out/dup.bin")).unwrap().len(), 200);
    assert!(outside.path().join("big.bin").exists());
    #[cfg(unix)]
    assert!(folder.join("out/link.bin").symlink_metadata().is_ok());
}

#[tokio::test]
async fn topics_outside_the_topics_dir_are_left_alone() {
    let env = common::env_with(|c| c.large_file_bytes = 10).await;
    let legacy = env.state.config.legacy_issues_dir.clone().unwrap().join("old");
    blob(&legacy.join("out/big.bin"), 50);
    nier::db::topics::insert_topic(&env.state.pool, "old", "task", &legacy.to_string_lossy(), "auto", "claude-code", 1).await.unwrap();
    let (_, v) = env.call("POST", "/api/upkeep/large", Some(json!({"dry_run": false}))).await;
    assert!(v["moves"].as_array().unwrap().is_empty());
    assert!(legacy.join("out/big.bin").exists());
}

#[tokio::test]
async fn the_daily_run_moves_large_files_too() {
    let env = common::env_with(|c| c.large_file_bytes = 10).await;
    let (_, folder, scratch) = topic(&env, "daily").await;
    blob(&folder.join("out/x.bin"), 50);
    nier::services::upkeep::daily(&env.state).await;
    assert!(scratch.join("out/x.bin").exists() && !folder.join("out/x.bin").exists());
}
