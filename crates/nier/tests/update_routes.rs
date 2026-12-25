mod common;
use axum::Router;
use axum::http::header;
use axum::routing::get;
use nier::services::update::{Phase, UpdateState};

const MANIFEST: &str = if cfg!(windows) { "/latest-windows.json" } else { "/latest.json" };
/// On Windows `systemctl --user` is `nier service`.
const START_UPDATE: &str = if cfg!(windows) { "service start --no-block nier-update.service" } else { "--user start --no-block nier-update.service" };

async fn serve_latest(build: &'static str) -> String {
    let app = Router::new().route(
        MANIFEST,
        get(move || async move {
            ([(header::CONTENT_TYPE, "application/json")], serde_json::json!({"build": build, "commit": "c", "subject": "s", "sha256": "h", "committed_at": nier::build_time() + 1000}).to_string())
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn fake_systemctl(dir: &std::path::Path, code: i32) -> (String, std::path::PathBuf) {
    let calls = dir.join("systemctl-calls");
    let script = common::fake_program(dir, "systemctl", &format!("echo \"$@\" >> {}\nexit {code}", common::sh_path(&calls)));
    (script.to_string_lossy().into_owned(), calls)
}

#[tokio::test]
async fn uc_update_5_a_machine_without_the_url_is_not_enabled() {
    let env = common::env().await;
    let (s, body) = env.call("GET", "/api/update", None).await;
    assert_eq!(s, 200);
    assert_eq!(body["enabled"], false);
    assert_eq!(body["available"], false);
    assert_eq!(body["current"], nier::BUILD_ID);
    let (s, _) = env.call("POST", "/api/update", None).await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn get_reports_a_newer_build_and_the_state() {
    let url = serve_latest("zzzzzzzzzzzz").await;
    let env = common::env_with(|c| c.update_url = Some(url)).await;
    let (s, body) = env.call("GET", "/api/update", None).await;
    assert_eq!(s, 200);
    assert_eq!((body["enabled"].as_bool(), body["available"].as_bool(), body["latest"].as_str()), (Some(true), Some(true), Some("zzzzzzzzzzzz")));
    assert!(body.get("state").is_none());
    let (_, same) = common::env_with(|c| c.update_url = Some("http://127.0.0.1:1".into())).await.call("GET", "/api/update", None).await;
    assert_eq!((same["enabled"].as_bool(), same["available"].as_bool()), (Some(true), Some(false)));
}

#[tokio::test]
async fn post_starts_the_unit_once_and_a_second_post_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let (bin, calls) = fake_systemctl(dir.path(), 0);
    let env = common::env_with(|c| {
        c.update_url = Some("http://127.0.0.1:1".into());
        c.systemctl_bin = bin;
    })
    .await;
    let (s, body) = env.call("POST", "/api/update", None).await;
    assert_eq!(s, 202);
    assert_eq!(body["started"], true);
    assert_eq!(std::fs::read_to_string(calls).unwrap().trim(), START_UPDATE);
    let (_, status) = env.call("GET", "/api/update", None).await;
    assert_eq!(status["state"]["state"], "running");
    let (s, _) = env.call("POST", "/api/update", None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn a_failed_unit_start_is_an_error_and_leaves_a_failed_state() {
    let dir = tempfile::tempdir().unwrap();
    let (bin, _) = fake_systemctl(dir.path(), 1);
    let env = common::env_with(|c| {
        c.update_url = Some("http://127.0.0.1:1".into());
        c.systemctl_bin = bin;
    })
    .await;
    let (s, _) = env.call("POST", "/api/update", None).await;
    assert_eq!(s, 500);
    let st: UpdateState = nier::services::update::read_state(&env.state.config.update_dir).unwrap();
    assert_eq!(st.state, Phase::Failed);
    let (s, _) = env.call("POST", "/api/update", None).await;
    assert_eq!(s, 500);
}
