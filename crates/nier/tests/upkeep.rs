mod common;
use nier::services::sort;
use serde_json::json;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const DAY: i64 = 86_400_000;

async fn topic(env: &common::Env, name: &str) -> i64 {
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
    t["id"].as_i64().unwrap()
}

#[tokio::test]
async fn weekly_proposes_archive_merge_and_a_worker_run_for_new_folders_only() {
    let env = common::env().await;
    let stale = topic(&env, "old-job").await;
    let a = topic(&env, "aether-jekyll").await;
    let b = topic(&env, "aether-jekyl").await;
    let fresh = topic(&env, "brand-new").await;
    let now = nier::db::now_ms();
    sqlx::query("UPDATE topics SET state = 'done', updated = ? WHERE id = ?").bind(now - 70 * DAY).bind(stale).execute(&env.state.pool).await.unwrap();
    sqlx::query("UPDATE topics SET created = ? WHERE id = ?").bind(now - 100 * DAY).bind(a).execute(&env.state.pool).await.unwrap();
    sqlx::query("UPDATE topics SET created = ? WHERE id IN (?, ?)").bind(now - 100 * DAY).bind(stale).bind(b).execute(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO sort_runs (topic_id, state, created, kind) VALUES (NULL, 'done', 1, 'full')").execute(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO sort_proposals (run_id, topic_id, action, reason, state, created, decided) VALUES (1, ?, 'task', 'ok', 'accepted', 1, ?)").bind(a).bind(now - 10 * DAY).execute(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO sort_proposals (run_id, topic_id, action, reason, state, created, decided) VALUES (1, ?, 'task', 'ok', 'accepted', 1, ?)").bind(stale).bind(now - 10 * DAY).execute(&env.state.pool).await.unwrap();
    sqlx::query("INSERT INTO sort_proposals (run_id, topic_id, action, reason, state, created, decided) VALUES (1, ?, 'task', 'ok', 'accepted', 1, ?)").bind(b).bind(now - 10 * DAY).execute(&env.state.pool).await.unwrap();
    assert!(sort::weekly_due(&env.state, now).await.unwrap());
    let (s, report) = env.call("POST", "/api/sort/weekly", None).await;
    assert_eq!(s, 200, "{report}");
    assert_eq!((report["archive"].as_i64(), report["merges"].as_i64(), report["new_folders"].as_i64()), (Some(1), Some(1), Some(1)));
    assert!(report["worker_run"].as_i64().is_some());
    let (_, props) = env.call("GET", "/api/sort/proposals?state=pending", None).await;
    let props = props.as_array().unwrap();
    let arch = props.iter().find(|p| p["action"] == "archive").unwrap();
    assert_eq!(arch["topic"], "old-job");
    assert!(arch["reason"].as_str().unwrap().contains("70 days"));
    let merge = props.iter().find(|p| p["action"] == "merge_into").unwrap();
    assert_eq!((merge["topic"].as_str(), merge["target"].as_str()), (Some("aether-jekyl"), Some("aether-jekyll")));
    let sent = env.wait_sent("nier-1", 2).await;
    assert!(sent[1].contains("1 folders"));
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    let scratch = topics.as_array().unwrap().iter().find(|t| t["name"].as_str().unwrap().starts_with("sort-")).unwrap();
    let index = std::fs::read_to_string(nier::services::topic_files::scratch_dir(&env.state.config, scratch["id"].as_i64().unwrap()).join("tmp/inputs/index.json")).unwrap();
    assert!(index.contains("brand-new") && !index.contains("old-job") && !index.contains("aether"));
    assert!(!sort::weekly_due(&env.state, now).await.unwrap());
    assert!(sort::weekly_due(&env.state, now + 8 * DAY).await.unwrap());
    sqlx::query("UPDATE sort_runs SET state = 'done'").execute(&env.state.pool).await.unwrap();
    let again = sort::weekly(&env.state, now + 8 * DAY).await.unwrap();
    assert_eq!((again.archive, again.merges), (0, 0));
    let _ = fresh;
}

#[cfg(unix)]
#[tokio::test]
async fn root_test_makes_a_blocking_sudo_script_item_once() {
    let env = common::env().await;
    let id = topic(&env, "job").await;
    let (s, item) = env.call("POST", "/api/dev/root-test", Some(json!({"topic": "job"}))).await;
    assert_eq!(s, 200);
    assert_eq!((item["kind"].as_str(), item["blocking"].as_bool(), item["sudo"].as_bool()), (Some("script"), Some(true), Some(true)));
    let script = env.topic_folder("job").await.join("pending/root-test.sh");
    assert_eq!(item["cmd"], script.to_string_lossy().as_ref());
    assert_eq!(item["body"], "#!/bin/bash\nid -u\n");
    assert_eq!(std::fs::read_to_string(&script).unwrap(), "#!/bin/bash\nid -u\n");
    #[cfg(unix)]
    assert_eq!(std::fs::metadata(&script).unwrap().permissions().mode() & 0o777, 0o755);
    let (_, again) = env.call("POST", "/api/dev/root-test", Some(json!({"topic": id.to_string()}))).await;
    assert_eq!(again["id"], item["id"]);
    let (s, _) = env.call("POST", "/api/dev/root-test", Some(json!({"topic": "nope"}))).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn the_daily_run_removes_folder_level_handoffs_once_and_keeps_thread_handoffs() {
    let env = common::env().await;
    topic(&env, "job").await;
    let folder = env.topic_folder("job").await;
    let legacy = env.state.config.topics_dir.parent().unwrap().join("legacy-issue");
    for f in [folder.join("handoffs/handoff-1.md"), folder.join("handoffs/handoff-2.md"), folder.join("handoffs/3/handoff-4.md"), legacy.join("handoffs/handoff-5.md")] {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "h").unwrap();
    }
    nier::db::topics::insert_topic(&env.state.pool, "legacy", "task", &legacy.to_string_lossy(), "auto", "claude-code", 1).await.unwrap();
    assert_eq!(nier::services::upkeep::remove_old_handoffs(&env.state).await.unwrap(), 2);
    assert!(!folder.join("handoffs/handoff-1.md").exists() && !folder.join("handoffs/handoff-2.md").exists());
    assert!(folder.join("handoffs/3/handoff-4.md").exists() && legacy.join("handoffs/handoff-5.md").exists());
    nier::services::upkeep::daily(&env.state).await;
    assert_eq!(nier::services::upkeep::remove_old_handoffs(&env.state).await.unwrap(), 0);
    assert!(folder.join("handoffs/3/handoff-4.md").exists());
}
