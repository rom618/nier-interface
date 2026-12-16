use crate::AppState;
use crate::engine::Key;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(500);
const GIVE_UP: Duration = Duration::from_secs(20);

pub fn close_after_allow(state: &AppState, thread_id: i64, key: u8) {
    let state = state.clone();
    tokio::spawn(async move {
        let started = std::time::Instant::now();
        let mut last = String::new();
        while started.elapsed() < GIVE_UP {
            let Some(running) = state.workers.get(thread_id) else { return };
            match state.engine.press(&running.handle, Key::PlanChoice(key)).await {
                Ok(()) => return,
                Err(e) => last = e.to_string(),
            }
            tokio::time::sleep(POLL).await;
        }
        tracing::warn!(thread_id, error = %last, "the plan dialog was not closed after the approval");
    });
}
