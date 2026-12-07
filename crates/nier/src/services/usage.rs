use crate::AppState;
use crate::config::UsageConfig;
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

pub struct HttpJson {
    name: &'static str,
    base: String,
    key_path: std::path::PathBuf,
    private_key: bool,
    client: reqwest::Client,
}

impl HttpJson {
    pub fn new(name: &'static str, base: &str, key_path: std::path::PathBuf, private_key: bool) -> Self {
        Self { name, base: base.trim_end_matches('/').to_string(), key_path, private_key, client: reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().expect("http client") }
    }
}

pub fn key_is_private(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o077 == 0)
}

#[async_trait]
impl JsonApi for HttpJson {
    async fn get(&self, path_and_query: &str) -> Result<Value, String> {
        if self.private_key && !key_is_private(&self.key_path) {
            return Err(format!("the {} key file {} is missing or readable by others (chmod 600)", self.name, self.key_path.display()));
        }
        let key = std::fs::read_to_string(&self.key_path).map_err(|_| format!("no {} key", self.name))?;
        let res = self.client.get(format!("{}{path_and_query}", self.base)).bearer_auth(key.trim()).send().await.map_err(|e| e.to_string())?;
        if !res.status().is_success() {
            return Err(format!("{} answered {}", self.name, res.status()));
        }
        res.json().await.map_err(|e| e.to_string())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub refuse: Option<String>,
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
        UsageConfig::Aether { url, key_path } => Arc::new(Aether::new(Arc::new(HttpJson::new("aether", url, key_path.clone(), false)))),
        UsageConfig::Ccflare { url, key_path } => Arc::new(Ccflare::new(Arc::new(HttpJson::new("ccflare", url, key_path.clone(), true)))),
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
        let api = HttpJson::new("ccflare", "http://127.0.0.1:9", key.clone(), true);
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(err.contains("chmod 600") && !err.contains("secret-value"), "{err}");
        assert!(!key_is_private(&key));
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(key_is_private(&key));
        let err = api.get("/api/me/bar").await.unwrap_err();
        assert!(!err.contains("chmod") && !err.contains("secret-value"), "{err}");
        assert!(!key_is_private(&dir.path().join("none")));
    }
}
