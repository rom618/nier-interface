use crate::db::agent as q;
use crate::db::{Pool, now_ms};
use crate::error::{ServiceError, ServiceResult};
use crate::services::auth;

pub const SCOPES: &[&str] = &["read", "write"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentKey {
    pub name: String,
    pub scope: String,
}

impl AgentKey {
    pub fn can_write(&self) -> bool {
        self.scope == "write"
    }
}

pub fn valid_key_name(name: &str) -> ServiceResult<()> {
    let ok = !name.is_empty() && name.len() <= 60 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok { Ok(()) } else { Err(ServiceError::BadRequest("key name must be 1 to 60 characters of letters, digits, - or _".into())) }
}

pub const WORKER_PREFIX: &str = "worker-";

pub fn worker_key_name(worker_id: i64) -> String {
    format!("{WORKER_PREFIX}{worker_id}")
}

pub async fn create(pool: &Pool, name: &str, scope: &str) -> ServiceResult<String> {
    if name.starts_with(WORKER_PREFIX) {
        return Err(ServiceError::BadRequest(format!("key names starting with {WORKER_PREFIX} are Nier's own worker keys")));
    }
    insert(pool, name, scope).await
}

pub async fn worker_thread(pool: &Pool, key: &AgentKey) -> ServiceResult<Option<i64>> {
    let Some(id) = key.name.strip_prefix(WORKER_PREFIX).and_then(|n| n.parse::<i64>().ok()) else { return Ok(None) };
    Ok(crate::db::workers::get(pool, id).await?.map(|w| w.thread_id))
}

pub async fn create_for_worker(pool: &Pool, worker_id: i64) -> ServiceResult<String> {
    insert(pool, &worker_key_name(worker_id), "write").await
}

pub async fn revoke_for_worker(pool: &Pool, worker_id: i64) -> ServiceResult<()> {
    q::revoke_key(pool, &worker_key_name(worker_id), now_ms()).await?;
    Ok(())
}

pub async fn revoke_orphan_worker_keys(pool: &Pool) -> ServiceResult<u64> {
    Ok(q::revoke_worker_keys_without_live_worker(pool, now_ms()).await?)
}

async fn insert(pool: &Pool, name: &str, scope: &str) -> ServiceResult<String> {
    valid_key_name(name)?;
    if !SCOPES.contains(&scope) {
        return Err(ServiceError::BadRequest(format!("scope must be one of {}", SCOPES.join(", "))));
    }
    if q::live_key_by_name(pool, name).await?.is_some() {
        return Err(ServiceError::Conflict(format!("a live key named {name} exists; revoke it first")));
    }
    let token = auth::random_token();
    q::insert_key(pool, name, &auth::hash(&token), scope, now_ms()).await?;
    Ok(token)
}

pub async fn verify(pool: &Pool, token: &str) -> ServiceResult<Option<AgentKey>> {
    if token.is_empty() || token.len() > 200 {
        return Ok(None);
    }
    let Some(row) = q::live_key_by_hash(pool, &auth::hash(token)).await? else { return Ok(None) };
    q::touch_key(pool, row.id, now_ms()).await?;
    Ok(Some(AgentKey { name: row.name, scope: row.scope }))
}

pub async fn revoke(pool: &Pool, name: &str) -> ServiceResult<()> {
    if q::revoke_key(pool, name, now_ms()).await? { Ok(()) } else { Err(ServiceError::NotFound) }
}

pub async fn list(pool: &Pool) -> ServiceResult<Vec<q::KeyRow>> {
    Ok(q::list_keys(pool).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names() {
        assert!(valid_key_name("phase-b_1").is_ok());
        assert!(valid_key_name("").is_err());
        assert!(valid_key_name("a b").is_err());
        assert!(valid_key_name(&"x".repeat(61)).is_err());
    }

    #[tokio::test]
    async fn create_verify_revoke_roundtrip_stores_only_the_hash() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::connect(&dir.path().join("k.db")).await.unwrap();
        let token = create(&pool, "t", "read").await.unwrap();
        assert_eq!(token.len(), 64);
        assert!(create(&pool, "t", "read").await.is_err());
        assert!(create(&pool, "u", "admin").await.is_err());
        let rows = list(&pool).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_ne!(rows[0].hash, token);
        assert_eq!(rows[0].hash, auth::hash(&token));
        let key = verify(&pool, &token).await.unwrap().unwrap();
        assert_eq!((key.name.as_str(), key.can_write()), ("t", false));
        assert!(verify(&pool, "nope").await.unwrap().is_none());
        revoke(&pool, "t").await.unwrap();
        assert!(verify(&pool, &token).await.unwrap().is_none());
        assert!(revoke(&pool, "t").await.is_err());
        create(&pool, "t", "write").await.unwrap();
        assert!(create(&pool, "worker-3", "write").await.is_err());
    }
}
