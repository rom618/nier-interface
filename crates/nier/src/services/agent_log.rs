use crate::AppState;
use crate::util::text::clip_chars;
use crate::db::agent::{self as q};
pub use crate::db::agent::WriteRow;
use crate::db::now_ms;
use crate::error::ServiceResult;

pub const MAX_LIST: i64 = 500;
const SUMMARY_MAX: usize = 300;

pub async fn record(state: &AppState, key_name: &str, route: &str, status: u16, summary: &str, applied_id: Option<i64>) {
    if status >= 500 {
        tracing::error!(target: "applog", component = "agent", key = key_name, route, status = u64::from(status), "agent route failed");
    } else {
        tracing::info!(target: "applog", component = "agent", key = key_name, route, status = u64::from(status), "agent write applied");
    }
    if let Err(e) = q::insert_write(&state.pool, now_ms(), key_name, route, i64::from(status), &clip_chars(summary, SUMMARY_MAX), applied_id).await {
        tracing::error!(error = %e, route, "agent write could not be logged");
    }
}

pub async fn list(state: &AppState, limit: Option<i64>) -> ServiceResult<Vec<WriteRow>> {
    Ok(q::list_writes(&state.pool, limit.unwrap_or(100).clamp(1, MAX_LIST)).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_are_clipped() {
        assert_eq!(clip_chars("short", SUMMARY_MAX), "short");
        assert_eq!(clip_chars(&"x".repeat(400), SUMMARY_MAX).chars().count(), SUMMARY_MAX + 3);
    }
}
