mod common;
use axum::Router;
use axum::http::header;
use axum::routing::get;
use nier::services::claude_version;
use std::os::unix::fs::PermissionsExt;

async fn serve_latest(build: &'static str) -> String {
    let app = Router::new().route(
        "/latest.json",
        get(move || async move {
            ([(header::CONTENT_TYPE, "application/json")], serde_json::json!({"build": build, "commit": "c", "subject": "s", "sha256": "h", "committed_at": nier::build_time() + 1000, "claude_version": "2.1.400 (Claude Code)"}).to_string())
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn fake_claude(dir: &std::path::Path, version: &str) -> String {
    let script = dir.join("claude-fake");
    std::fs::write(&script, format!("#!/bin/sh\necho \"{version} (Claude Code)\"\n")).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script.to_string_lossy().into_owned()
}

async fn notices(env: &common::Env) -> Vec<nier::services::items::ItemView> {
    nier::services::items::list(&env.state, None, None, true).await.unwrap().into_iter().filter(|i| i.text.starts_with("Claude Code updated to")).collect()
}

#[tokio::test]
async fn a_newer_claude_with_an_update_ready_opens_one_item_only() {
    let dir = tempfile::tempdir().unwrap();
    let url = serve_latest("zzzzzzzzzzzz").await;
    let bin = fake_claude(dir.path(), "99.0.0");
    let env = common::env_with(|c| {
        c.update_url = Some(url);
        c.claude_bin = bin;
    })
    .await;
    claude_version::check(&env.state).await;
    let found = notices(&env).await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, "later");
    assert!(found[0].text.contains("99.0.0"));
    assert!(found[0].text.contains("Settings > About > Update"));
    claude_version::check(&env.state).await;
    assert_eq!(notices(&env).await.len(), 1);
    let n = claude_version::read_notified(&env.state.config.update_dir).unwrap();
    assert_eq!((n.version.as_str(), n.item_id), ("99.0.0", Some(found[0].id)));
}

#[tokio::test]
async fn a_newer_claude_without_an_update_opens_no_item_but_the_status_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let url = serve_latest(nier::BUILD_ID).await;
    let bin = fake_claude(dir.path(), "99.0.0");
    let env = common::env_with(|c| {
        c.update_url = Some(url);
        c.claude_bin = bin;
    })
    .await;
    claude_version::check(&env.state).await;
    assert!(notices(&env).await.is_empty());
    let (_, body) = env.call("GET", "/api/update", None).await;
    assert_eq!(body["claude_newer"], true);
    assert_eq!(body["claude_version"], "99.0.0");
    assert_eq!(body["checked_with"], claude_version::tested());
}

#[tokio::test]
async fn a_developer_install_gets_no_item_and_no_claude_fields() {
    let dir = tempfile::tempdir().unwrap();
    let bin = fake_claude(dir.path(), "99.0.0");
    let env = common::env_with(|c| c.claude_bin = bin).await;
    claude_version::check(&env.state).await;
    assert!(notices(&env).await.is_empty());
    let (_, body) = env.call("GET", "/api/update", None).await;
    assert_eq!(body["claude_newer"], false);
    assert!(body.get("claude_version").is_none());
}

#[tokio::test]
async fn the_item_closes_once_this_build_has_caught_up() {
    let dir = tempfile::tempdir().unwrap();
    let url = serve_latest("zzzzzzzzzzzz").await;
    let newer = fake_claude(dir.path(), "99.0.0");
    let env = common::env_with(|c| {
        c.update_url = Some(url);
        c.claude_bin = newer;
    })
    .await;
    claude_version::check(&env.state).await;
    let id = notices(&env).await[0].id;
    let same = format!("{}", claude_version::tested());
    let dir2 = tempfile::tempdir().unwrap();
    let mut config = (*env.state.config).clone();
    config.claude_bin = fake_claude(dir2.path(), &same);
    let mut state = env.state.clone();
    state.config = std::sync::Arc::new(config);
    state.update = std::sync::Arc::new(Default::default());
    claude_version::check(&state).await;
    let after = notices(&env).await;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, id);
    assert!(after[0].closed.is_some());
    assert!(claude_version::read_notified(&env.state.config.update_dir).is_none());
}
