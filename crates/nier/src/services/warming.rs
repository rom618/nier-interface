use crate::AppState;
use crate::db::warmups::{self as q, NewWarmup, WarmupRow};
use crate::db::{now_ms, topics as topics_q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::workers::Running;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub const MIN_WARM_TOKENS: i64 = 50_000;
pub const LARGE_TOKENS: i64 = 200_000;
pub const CACHE_TTL_MS: i64 = 60 * 60 * 1000;
pub const WARM_EVERY_MS: i64 = 55 * 60 * 1000;
pub const WARM_LATEST_MS: i64 = 58 * 60 * 1000;
pub const MEDIUM_EXTRA_MS: i64 = 60 * 60 * 1000;
pub const LARGE_EXTRA_MS: i64 = 4 * 60 * 60 * 1000;
pub const CEILING_MS: i64 = 8 * 60 * 60 * 1000;
pub const GUARD_PERCENT: f64 = 90.0;
pub const LIMITS_MAX_AGE_SECS: i64 = 900;

pub fn warm_until_idle_ms(context_tokens: i64) -> i64 {
    if context_tokens < MIN_WARM_TOKENS {
        return 0;
    }
    let extra = if context_tokens >= LARGE_TOKENS { LARGE_EXTRA_MS } else { MEDIUM_EXTRA_MS };
    (CACHE_TTL_MS + extra).min(CEILING_MS)
}

pub fn should_warm(context_tokens: i64, idle_ms: i64, since_last_call_ms: i64) -> bool {
    let limit = warm_until_idle_ms(context_tokens);
    limit > 0 && idle_ms < limit && since_last_call_ms >= WARM_EVERY_MS && since_last_call_ms < WARM_LATEST_MS
}

pub fn swap_after_ms(context_tokens: i64, small_secs: i64) -> i64 {
    match warm_until_idle_ms(context_tokens) {
        0 => small_secs * 1000,
        limit => limit,
    }
}

pub fn guards_allow(limits_json: &str, now_secs: i64) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(limits_json) else { return true };
    let updated = v.get("updated_at").and_then(Value::as_i64).unwrap_or(0);
    if now_secs - updated > LIMITS_MAX_AGE_SECS {
        return true;
    }
    ["five_hour", "seven_day"].iter().all(|w| v.pointer(&format!("/{w}/used_percentage")).and_then(Value::as_f64).is_none_or(|p| p < GUARD_PERCENT))
}

fn guards_ok(state: &AppState, now_ms: i64) -> bool {
    std::fs::read_to_string(&state.config.rate_limits_path).map(|t| guards_allow(&t, now_ms / 1000)).unwrap_or(true)
}

pub async fn request_warm(dir: &Path, session: &str, id: i64, wait: Duration) -> Result<Value, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let answer = dir.join(format!("{session}.answer"));
    let _ = std::fs::remove_file(&answer);
    let not_after = id / 1000 + wait.as_secs() as i64 + 30;
    std::fs::write(dir.join(format!("{session}.request")), json!({"id": id, "not_after": not_after}).to_string()).map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    while started.elapsed() < wait {
        if let Ok(text) = std::fs::read_to_string(&answer)
            && let Ok(v) = serde_json::from_str::<Value>(&text)
            && v.get("id").and_then(Value::as_i64) == Some(id)
        {
            let _ = std::fs::remove_file(&answer);
            return Ok(v);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = std::fs::remove_file(dir.join(format!("{session}.request")));
    Err("no answer from the session".into())
}

async fn warm_one(state: &AppState, running: &Arc<Running>, session: &str, now: i64) -> ServiceResult<bool> {
    let thread = topics_q::get_thread(&state.pool, running.thread_id).await?.ok_or(ServiceError::NotFound)?;
    let result = request_warm(&state.config.warm_dir, session, now, Duration::from_secs(state.config.warm_wait_secs)).await;
    let (ok, cache_read, input, output, reason) = match &result {
        Ok(v) if v.get("ok").and_then(Value::as_bool) == Some(true) => {
            let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
            (true, n("cache_read"), n("input"), n("output"), None)
        }
        Ok(v) => (false, 0, 0, 0, Some(v.get("reason").and_then(Value::as_str).unwrap_or("not answered").to_string())),
        Err(e) => (false, 0, 0, 0, Some(e.clone())),
    };
    q::insert(&state.pool, &NewWarmup { thread_id: running.thread_id, topic_id: thread.topic_id, session_id: session, ts: now, ok, cache_read, input, output, reason: reason.as_deref() }).await?;
    running.status.lock().unwrap().last_warm = now;
    Ok(ok)
}

pub async fn tick(state: &AppState, now: i64) -> usize {
    if !guards_ok(state, now) {
        return 0;
    }
    let mut warmed = 0;
    for running in state.workers.all() {
        let (ctx, idle, since, session, blocked) = {
            let s = running.status.lock().unwrap();
            let since = now - s.last_activity.max(s.last_warm);
            (s.context_tokens, now - s.last_activity, since, s.session_id.clone(), s.working || s.stopping || !s.open_tools.is_empty())
        };
        let Some(session) = session else { continue };
        if blocked || !should_warm(ctx, idle, since) {
            continue;
        }
        let Ok(Some(thread)) = topics_q::get_thread(&state.pool, running.thread_id).await else { continue };
        if thread.state != "active" || crate::db::pending::count_open_for_thread(&state.pool, thread.id).await.unwrap_or(1) > 0 {
            continue;
        }
        if warm_one(state, &running, &session, now).await.unwrap_or(false) {
            warmed += 1;
        }
    }
    warmed
}

pub async fn history(state: &AppState, thread_id: i64) -> ServiceResult<Vec<WarmupRow>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    Ok(q::for_thread(&state.pool, thread_id, 100).await?)
}

pub fn spawn_warmer(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            tick(&state, now_ms()).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_b_windows() {
        assert_eq!(warm_until_idle_ms(10_000), 0);
        assert_eq!(warm_until_idle_ms(49_999), 0);
        assert_eq!(warm_until_idle_ms(50_000), 2 * 3600 * 1000);
        assert_eq!(warm_until_idle_ms(199_999), 2 * 3600 * 1000);
        assert_eq!(warm_until_idle_ms(200_000), 5 * 3600 * 1000);
        assert!(warm_until_idle_ms(1_000_000) <= CEILING_MS);
    }

    #[test]
    fn warm_only_when_due_and_inside_window() {
        let h = 3600 * 1000;
        assert!(!should_warm(10_000, 2 * h, 2 * h));
        assert!(!should_warm(100_000, 30 * 60 * 1000, 30 * 60 * 1000));
        assert!(should_warm(100_000, 56 * 60 * 1000, 56 * 60 * 1000));
        assert!(!should_warm(100_000, 3 * h, 3 * h));
        assert!(should_warm(300_000, 3 * h, 56 * 60 * 1000));
        assert!(!should_warm(300_000, 6 * h, 6 * h));
    }

    #[test]
    fn never_warms_a_cache_that_may_have_expired() {
        let m = 60 * 1000;
        assert!(should_warm(300_000, 57 * m, 57 * m));
        assert!(!should_warm(300_000, 58 * m, 58 * m));
        assert!(!should_warm(300_000, 90 * m, 90 * m));
        assert!(!should_warm(300_000, 3 * 60 * m, 61 * m));
    }

    #[test]
    fn swap_threshold_follows_the_window() {
        assert_eq!(swap_after_ms(1_000, 3300), 3_300_000);
        assert_eq!(swap_after_ms(100_000, 3300), 7_200_000);
    }

    #[test]
    fn usage_guards() {
        let now = 1_000_000;
        assert!(guards_allow(&format!(r#"{{"five_hour":{{"used_percentage":50}},"seven_day":{{"used_percentage":50}},"updated_at":{now}}}"#), now));
        assert!(!guards_allow(&format!(r#"{{"five_hour":{{"used_percentage":91}},"seven_day":{{"used_percentage":10}},"updated_at":{now}}}"#), now));
        assert!(!guards_allow(&format!(r#"{{"five_hour":{{"used_percentage":10}},"seven_day":{{"used_percentage":90}},"updated_at":{now}}}"#), now));
        assert!(guards_allow(&format!(r#"{{"five_hour":{{"used_percentage":99}},"updated_at":{}}}"#, now - 5000), now));
        assert!(guards_allow("not json", now));
    }
}
