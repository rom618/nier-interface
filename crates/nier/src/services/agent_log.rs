use crate::AppState;
use crate::db::agent::{self as q, WriteRow};
use crate::db::now_ms;
use crate::error::ServiceResult;

pub const MAX_LIST: i64 = 500;
const SUMMARY_MAX: usize = 300;

fn clip(s: &str) -> String {
    let cut: String = s.chars().take(SUMMARY_MAX).collect();
    if s.chars().count() > SUMMARY_MAX { format!("{cut}...") } else { cut }
}

pub async fn record(state: &AppState, key_name: &str, route: &str, status: u16, summary: &str, applied_id: Option<i64>) {
    if let Err(e) = q::insert_write(&state.pool, now_ms(), key_name, route, i64::from(status), &clip(summary), applied_id).await {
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
        assert_eq!(clip("short"), "short");
        assert_eq!(clip(&"x".repeat(400)).chars().count(), SUMMARY_MAX + 3);
    }
}
