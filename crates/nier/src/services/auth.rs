use crate::AppState;
use crate::db::{now_ms, sessions as q};
use crate::error::{ServiceError, ServiceResult};
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::Path;

pub const SESSION_COOKIE: &str = "nier_session";
pub const APP_NAME: &str = "nier";

#[derive(Clone, Debug)]
pub struct Person {
    pub session: String,
    pub read_only: bool,
}

pub const GATE_SESSION: &str = "gate";

#[derive(Clone, Debug, Deserialize)]
pub struct Redeemed {
    pub user: String,
    pub device: i64,
    pub name: String,
}

#[async_trait]
pub trait Signin: Send + Sync {
    async fn redeem(&self, code: &str) -> Result<Option<Redeemed>, String>;
    async fn active(&self, devices: &[i64]) -> Result<Vec<i64>, String>;
}

pub struct CielSignin {
    base: Option<String>,
    client: reqwest::Client,
}

impl CielSignin {
    pub fn new(base: Option<&str>) -> Self {
        Self { base: base.map(|b| b.trim_end_matches('/').to_string()), client: reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build().expect("http client") }
    }
}

#[async_trait]
impl Signin for CielSignin {
    async fn redeem(&self, code: &str) -> Result<Option<Redeemed>, String> {
        let base = self.base.as_deref().ok_or("NIER_CIEL_URL is not set")?;
        let res = self.client.post(format!("{base}/api/signin/redeem")).json(&serde_json::json!({"app": APP_NAME, "code": code})).send().await.map_err(|e| e.to_string())?;
        if res.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Ok(None);
        }
        if !res.status().is_success() {
            return Err(format!("ciel answered {}", res.status()));
        }
        res.json::<Redeemed>().await.map(Some).map_err(|e| e.to_string())
    }

    async fn active(&self, devices: &[i64]) -> Result<Vec<i64>, String> {
        #[derive(Deserialize)]
        struct Active {
            active: Vec<i64>,
        }
        let base = self.base.as_deref().ok_or("NIER_CIEL_URL is not set")?;
        let res = self.client.post(format!("{base}/api/signin/active")).json(&serde_json::json!({"app": APP_NAME, "devices": devices})).send().await.map_err(|e| e.to_string())?;
        if !res.status().is_success() {
            return Err(format!("ciel answered {}", res.status()));
        }
        res.json::<Active>().await.map(|a| a.active).map_err(|e| e.to_string())
    }
}

pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("os randomness");
    hex::encode(bytes)
}

pub fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

pub fn ensure_client_token(path: &Path) -> std::io::Result<String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Ok(existing) = std::fs::read_to_string(path) {
        let token = existing.trim().to_string();
        if token.len() >= 32 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            return Ok(token);
        }
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let token = random_token();
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(token.as_bytes())?;
    Ok(token)
}

pub async fn person_from_headers(state: &AppState, client_header: Option<&str>, gate_header: Option<&str>, cookie: Option<&str>) -> ServiceResult<Option<Person>> {
    let mirror = state.config.mirror;
    if let Some(t) = client_header
        && constant_time_eq(t, &state.client_token)
    {
        return Ok(Some(Person { session: "client".into(), read_only: mirror }));
    }
    if let (Some(secret), Some(g)) = (state.config.gate_secret.as_deref(), gate_header)
        && constant_time_eq(g, secret)
    {
        return Ok(Some(Person { session: GATE_SESSION.into(), read_only: true }));
    }
    if mirror {
        return Ok(None);
    }
    if let Some(c) = cookie {
        let id_hash = hash(c);
        if q::get(&state.pool, &id_hash).await?.is_some() {
            q::touch(&state.pool, &id_hash, now_ms()).await?;
            return Ok(Some(Person { session: id_hash, read_only: false }));
        }
    }
    Ok(None)
}

pub async fn sign_in(state: &AppState, code: &str) -> ServiceResult<String> {
    let Some(user) = state.config.signin_user.as_deref() else { return Err(ServiceError::Forbidden("sign-in is off: NIER_SIGNIN_USER is not set".into())) };
    let redeemed = match state.signin.redeem(code).await {
        Ok(Some(r)) => r,
        Ok(None) => return Err(ServiceError::Unauthorized),
        Err(e) => return Err(ServiceError::Internal(format!("ciel sign-in failed: {e}"))),
    };
    if redeemed.user != user {
        return Err(ServiceError::Forbidden("this user may not sign in".into()));
    }
    let token = random_token();
    q::insert(&state.pool, &hash(&token), &redeemed.user, &redeemed.device.to_string(), now_ms()).await?;
    Ok(token)
}

pub async fn reconcile(state: &AppState) -> ServiceResult<u64> {
    let devices = q::devices(&state.pool).await?;
    let ids: Vec<i64> = devices.iter().filter_map(|d| d.parse().ok()).collect();
    if ids.is_empty() {
        return Ok(0);
    }
    let Ok(active) = state.signin.active(&ids).await else { return Ok(0) };
    let mut removed = 0;
    for id in ids {
        if !active.contains(&id) {
            removed += q::delete_device(&state.pool, &id.to_string()).await?;
        }
    }
    Ok(removed)
}

pub fn spawn_reconciler(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
        tick.tick().await;
        loop {
            tick.tick().await;
            if let Err(e) = reconcile(&state).await {
                tracing::warn!(error = %e, "sign-in reconcile failed");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_compares_whole_values() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "abcd"));
        assert!(!constant_time_eq("", "a"));
    }

    #[test]
    fn client_token_is_created_private_and_stable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state/client-token");
        let first = ensure_client_token(&path).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(ensure_client_token(&path).unwrap(), first);
    }
}
