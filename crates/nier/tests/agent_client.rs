mod common;
use nier::services::agent_keys;
use std::path::{Path, PathBuf};

fn client() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/nier/skills/nier/scripts/agent-client.py")
}

async fn serve(env: &common::Env) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = env.app();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

async fn run(url: &str, home: &Path, agent_key: Option<&str>) -> (bool, String) {
    // Windows does not run a script by its shebang line.
    #[cfg(unix)]
    let mut cmd = tokio::process::Command::new(client());
    #[cfg(windows)]
    let mut cmd = tokio::process::Command::new("python");
    #[cfg(windows)]
    cmd.arg(client());
    cmd.args(["nier", "GET", "/topics"]).env_clear().env("PATH", std::env::var("PATH").unwrap()).env("HOME", home).env("NIER_URL", url);
    // Python reads the profile there, and its sockets need the system folder.
    #[cfg(windows)]
    cmd.env("USERPROFILE", home).env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    if let Some(k) = agent_key {
        cmd.env("NIER_AGENT_KEY", k);
    }
    let out = cmd.output().await.unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[tokio::test]
async fn the_skill_client_uses_nier_agent_key_before_the_key_file() {
    let env = common::env().await;
    let url = serve(&env).await;
    let home = env.dir.path().join("home");
    std::fs::create_dir_all(home.join(".config/nier")).unwrap();
    let (ok, out) = run(&url, &home, None).await;
    assert!(!ok && out.contains("key file not readable"), "{out}");
    let file_key = agent_keys::create(&env.state.pool, "person", "read").await.unwrap();
    std::fs::write(home.join(".config/nier/agent-key"), &file_key).unwrap();
    let (ok, out) = run(&url, &home, None).await;
    assert!(ok, "{out}");
    agent_keys::revoke(&env.state.pool, "person").await.unwrap();
    let worker_key = agent_keys::create_for_worker(&env.state.pool, 7).await.unwrap();
    let (ok, out) = run(&url, &home, Some(&worker_key)).await;
    assert!(ok, "the env key wins over the revoked key file: {out}");
    let (ok, out) = run(&url, &home, None).await;
    assert!(!ok && out.contains("401"), "{out}");
}
