pub mod ccflare;
pub mod stats;

use crate::AppState;
use crate::config::{KeySource, UsageConfig};
use crate::error::{ServiceError, ServiceResult};
use crate::services::ccflare::{Ccflare, PoolFamily, PoolStats};
use crate::services::stats::{Aether, StatsAccount, ThreadAccount, UsageAccount};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use utoipa::ToSchema;

#[async_trait]
pub trait JsonApi: Send + Sync {
    async fn get(&self, path_and_query: &str) -> Result<Value, String>;
}

pub const KEY_COMMAND_TTL: std::time::Duration = std::time::Duration::from_secs(600);
const KEY_COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

pub struct HttpJson {
    name: &'static str,
    base: String,
    key: KeySource,
    key_ttl: std::time::Duration,
    cached: tokio::sync::Mutex<Option<(std::time::Instant, String)>>,
    client: reqwest::Client,
}

impl HttpJson {
    pub fn new(name: &'static str, base: &str, key: KeySource) -> Self {
        Self { name, base: base.trim_end_matches('/').to_string(), key, key_ttl: KEY_COMMAND_TTL, cached: tokio::sync::Mutex::new(None), client: reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().expect("http client") }
    }

    pub fn with_key_ttl(mut self, ttl: std::time::Duration) -> Self {
        self.key_ttl = ttl;
        self
    }

    async fn key(&self, renew: bool) -> Result<String, String> {
        match &self.key {
            KeySource::File { path, private } => {
                if *private && !key_is_private(path) {
                    return Err(format!("the {} key file {} is missing or readable by others (chmod 600)", self.name, path.display()));
                }
                std::fs::read_to_string(path).map(|k| k.trim().to_string()).map_err(|_| format!("no {} key", self.name))
            }
            KeySource::Command(argv) => {
                let mut cached = self.cached.lock().await;
                if !renew && let Some((at, key)) = cached.as_ref() && at.elapsed() < self.key_ttl {
                    return Ok(key.clone());
                }
                *cached = None;
                let key = run_key_command(self.name, argv).await?;
                *cached = Some((std::time::Instant::now(), key.clone()));
                Ok(key)
            }
        }
    }

    async fn send(&self, path_and_query: &str, key: &str) -> Result<reqwest::Response, String> {
        self.client.get(format!("{}{path_and_query}", self.base)).bearer_auth(key).send().await.map_err(|e| describe(&e))
    }
}

fn describe(e: &reqwest::Error) -> String {
    let kind = if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        "connect"
    } else if e.is_decode() {
        "decode"
    } else if e.is_body() {
        "body"
    } else {
        "request"
    };
    let mut text = format!("{e} ({kind})");
    let mut cause = std::error::Error::source(e);
    while let Some(c) = cause {
        text.push_str(&format!(": {c}"));
        cause = c.source();
    }
    text
}

async fn run_key_command(name: &str, argv: &[String]) -> Result<String, String> {
    let (program, args) = argv.split_first().ok_or_else(|| format!("the {name} key command is empty"))?;
    let child = tokio::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(KEY_COMMAND_TIMEOUT, child).await.map_err(|_| format!("the {name} key command `{program}` took over {} s", KEY_COMMAND_TIMEOUT.as_secs()))?.map_err(|e| format!("the {name} key command `{program}` did not start: {e}"))?;
    let key = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || key.is_empty() {
        return Err(format!("the {name} key command `{program}` gave no key ({})", out.status));
    }
    Ok(key)
}

pub fn key_is_private(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o077 == 0)
}

#[async_trait]
impl JsonApi for HttpJson {
    async fn get(&self, path_and_query: &str) -> Result<Value, String> {
        let mut res = self.send(path_and_query, &self.key(false).await?).await?;
        if res.status() == reqwest::StatusCode::UNAUTHORIZED && matches!(self.key, KeySource::Command(_)) {
            res = self.send(path_and_query, &self.key(true).await?).await?;
        }
        if !res.status().is_success() {
            return Err(format!("{} answered {}", self.name, res.status()));
        }
        res.json().await.map_err(|e| describe(&e))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub refuse: Option<String>,
    pub exhausted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TopicCost {
    Points(f64),
    Share { account_pct: f64, eur: f64 },
}

#[derive(Clone, Debug, Serialize, ToSchema)]
#[serde(tag = "model", rename_all = "lowercase")]
pub enum UsageView {
    None,
    Accounts { accounts: Vec<UsageAccount> },
    Pool { families: Vec<PoolFamily> },
}

#[derive(Clone, Debug, Serialize, ToSchema)]
#[serde(tag = "model", rename_all = "lowercase")]
pub enum StatsView {
    None,
    Accounts { accounts: Vec<StatsAccount> },
    Pool { pool: PoolStats },
}

#[async_trait]
pub trait UsageSource: Send + Sync {
    fn name(&self) -> &'static str;
    async fn usage(&self, state: &AppState, now_ms: i64) -> ServiceResult<UsageView>;
    async fn stats(&self, state: &AppState, now_ms: i64) -> ServiceResult<StatsView>;
    async fn thread_accounts(&self, state: &AppState, now_ms: i64) -> ServiceResult<Vec<ThreadAccount>>;
    async fn topic_cost(&self, state: &AppState, topic_id: i64, now_ms: i64) -> ServiceResult<TopicCost>;
    async fn limits(&self, now_ms: i64) -> Result<Limits, String>;
    fn limits_file_fallback(&self) -> bool {
        false
    }
}

pub struct NoUsage;

#[async_trait]
impl UsageSource for NoUsage {
    fn name(&self) -> &'static str {
        "none"
    }
    async fn usage(&self, _: &AppState, _: i64) -> ServiceResult<UsageView> {
        Ok(UsageView::None)
    }
    async fn stats(&self, _: &AppState, _: i64) -> ServiceResult<StatsView> {
        Ok(StatsView::None)
    }
    async fn thread_accounts(&self, _: &AppState, _: i64) -> ServiceResult<Vec<ThreadAccount>> {
        Ok(Vec::new())
    }
    async fn topic_cost(&self, _: &AppState, _: i64, _: i64) -> ServiceResult<TopicCost> {
        Err(ServiceError::Conflict("usage is off: NIER_USAGE is not set".into()))
    }
    async fn limits(&self, _: i64) -> Result<Limits, String> {
        Err("usage is off: NIER_USAGE is not set".into())
    }
}

pub fn from_config(config: &UsageConfig) -> Arc<dyn UsageSource> {
    match config {
        UsageConfig::None => Arc::new(NoUsage),
        UsageConfig::Aether { url, key_path } => Arc::new(Aether::new(Arc::new(HttpJson::new("aether", url, KeySource::File { path: key_path.clone(), private: false })))),
        UsageConfig::Ccflare { url, key } => Arc::new(Ccflare::new(Arc::new(HttpJson::new("ccflare", url, key.clone())))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn a_ccflare_key_readable_by_others_is_refused_before_any_request() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        std::fs::write(&key, "secret-value\n").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
        let api = HttpJson::new("ccflare", "http://127.0.0.1:9", KeySource::File { path: key.clone(), private: true });
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(err.contains("chmod 600") && !err.contains("secret-value"), "{err}");
        assert!(!key_is_private(&key));
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(key_is_private(&key));
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(!err.contains("chmod") && !err.contains("secret-value"), "{err}");
        assert!(!key_is_private(&dir.path().join("none")));
    }

    #[tokio::test]
    async fn a_failed_request_says_whether_it_timed_out_or_could_not_connect_and_why() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        std::fs::write(&key, "k\n").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let api = HttpJson::new("ccflare", "http://127.0.0.1:9", KeySource::File { path: key.clone(), private: true });
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(err.starts_with("error sending request") && err.contains("(connect)") && err.contains("Connection refused"), "{err}");

        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let slow = HttpJson { client: reqwest::Client::builder().timeout(std::time::Duration::from_millis(100)).build().unwrap(), ..HttpJson::new("ccflare", &format!("http://{}", silent.local_addr().unwrap()), KeySource::File { path: key, private: true }) };
        let err = slow.get("/api/me/bar").await.unwrap_err();
        assert!(err.starts_with("error sending request") && err.contains("(timeout)") && err.contains("timed out"), "{err}");
    }

    async fn serve_accepting(accepted: Arc<std::sync::Mutex<String>>) -> String {
        use axum::http::{HeaderMap, StatusCode};
        let app = axum::Router::new().route(
            "/api/me/bar",
            axum::routing::get(move |headers: HeaderMap| {
                let accepted = accepted.clone();
                async move {
                    let sent = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    if sent == format!("Bearer {}", accepted.lock().unwrap()) { (StatusCode::OK, "{\"ok\":true}") } else { (StatusCode::UNAUTHORIZED, "{}") }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    fn fake_concierge(dir: &std::path::Path) -> Vec<String> {
        let script = dir.join("concierge");
        std::fs::write(&script, format!("#!/bin/sh\necho run >> {0}/runs\ncat {0}/value\n", dir.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        vec![script.display().to_string(), "key".into(), "claude-code".into()]
    }

    fn runs(dir: &std::path::Path) -> usize {
        std::fs::read_to_string(dir.join("runs")).unwrap_or_default().lines().count()
    }

    #[tokio::test]
    async fn the_key_command_is_cached_and_rerun_on_a_401_or_once_expired() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("value"), "k1\n").unwrap();
        let accepted = Arc::new(std::sync::Mutex::new("k1".to_string()));
        let base = serve_accepting(accepted.clone()).await;
        let api = HttpJson::new("ccflare", &base, KeySource::Command(fake_concierge(dir.path())));
        assert_eq!(api.get("/api/me/bar").await.unwrap(), serde_json::json!({"ok": true}));
        api.get("/api/me/bar").await.unwrap();
        assert_eq!(runs(dir.path()), 1, "cached in memory");

        std::fs::write(dir.path().join("value"), "k2\n").unwrap();
        *accepted.lock().unwrap() = "k2".into();
        api.get("/api/me/bar").await.unwrap();
        assert_eq!(runs(dir.path()), 2, "a 401 runs the command again, once");

        *accepted.lock().unwrap() = "k3".into();
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert_eq!((err.as_str(), runs(dir.path())), ("ccflare answered 401 Unauthorized", 3));

        let short = HttpJson::new("ccflare", &base, KeySource::Command(fake_concierge(dir.path()))).with_key_ttl(std::time::Duration::from_millis(50));
        std::fs::write(dir.path().join("value"), "k3\n").unwrap();
        short.get("/api/me/bar").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        short.get("/api/me/bar").await.unwrap();
        assert_eq!(runs(dir.path()), 5, "an expired key is asked again");
        assert!(!dir.path().join("key").exists() && std::fs::read_dir(dir.path()).unwrap().count() == 3, "nothing written but the fake's own files");
    }

    #[tokio::test]
    async fn a_failing_key_command_says_so_without_its_output() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("concierge");
        std::fs::write(&script, "#!/bin/sh\necho secret-value\nexit 3\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let api = HttpJson::new("ccflare", "http://127.0.0.1:9", KeySource::Command(vec![script.display().to_string()]));
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(err.contains("gave no key") && !err.contains("secret-value"), "{err}");
        let missing = HttpJson::new("ccflare", "http://127.0.0.1:9", KeySource::Command(vec![dir.path().join("none").display().to_string()]));
        assert!(missing.get("/api/me/bar").await.unwrap_err().contains("did not start"));
    }
}
