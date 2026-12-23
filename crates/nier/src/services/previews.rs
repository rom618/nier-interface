use crate::AppState;
use crate::error::ServiceResult;
use crate::services::{auth, topic_files};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const TTL: Duration = Duration::from_secs(60);
pub const MINT_SUFFIX: &str = "/folder/preview";

struct Slot {
    file: topic_files::RawFile,
    expires: Instant,
}

#[derive(Default)]
pub struct Previews {
    slots: Mutex<HashMap<String, Slot>>,
}

impl Previews {
    pub fn insert(&self, file: topic_files::RawFile, now: Instant) -> String {
        let token = auth::random_token();
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots.retain(|_, s| s.expires > now);
        slots.insert(token.clone(), Slot { file, expires: now + TTL });
        token
    }

    pub fn take(&self, token: &str, now: Instant) -> Option<topic_files::RawFile> {
        let slot = self.slots.lock().unwrap_or_else(PoisonError::into_inner).remove(token)?;
        (slot.expires > now).then_some(slot.file)
    }
}

pub fn is_mint_path(path: &str) -> bool {
    path.starts_with("/api/topics/") && path.ends_with(MINT_SUFFIX)
}

pub async fn mint(state: &AppState, topic_id: i64, rel: &str) -> ServiceResult<String> {
    let file = topic_files::read_raw(state, topic_id, rel).await?;
    Ok(format!("/preview/{}", state.previews.insert(file, Instant::now())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(body: &[u8]) -> topic_files::RawFile {
        topic_files::RawFile { bytes: body.to_vec(), content_type: "text/html; charset=utf-8" }
    }

    #[test]
    fn a_token_is_long_random_and_serves_once() {
        let p = Previews::default();
        let t0 = Instant::now();
        let a = p.insert(file(b"a"), t0);
        let b = p.insert(file(b"b"), t0);
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert_eq!(p.take(&a, t0).unwrap().bytes, b"a");
        assert!(p.take(&a, t0).is_none());
        assert_eq!(p.take(&b, t0).unwrap().bytes, b"b");
    }

    #[test]
    fn a_token_expires_after_sixty_seconds_and_stale_ones_are_pruned() {
        let p = Previews::default();
        let t0 = Instant::now();
        let old = p.insert(file(b"old"), t0);
        let kept = p.insert(file(b"kept"), t0);
        assert!(p.take(&kept, t0 + TTL - Duration::from_millis(1)).is_some());
        let fresh = p.insert(file(b"fresh"), t0 + TTL);
        assert!(p.take(&old, t0 + TTL).is_none());
        assert_eq!(p.slots.lock().unwrap().len(), 1);
        assert!(p.take(&fresh, t0 + TTL).is_some());
        assert!(p.take("nope", t0).is_none());
    }

    #[test]
    fn only_the_mint_route_is_a_mint_path() {
        assert!(is_mint_path("/api/topics/3/folder/preview"));
        assert!(!is_mint_path("/api/topics/3/folder/raw"));
        assert!(!is_mint_path("/api/threads/3/folder/preview"));
    }
}
