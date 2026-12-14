use crate::AppState;
use crate::db;

pub struct Health {
    pub ok: bool,
    pub workers: usize,
    pub db: bool,
    pub delivering: usize,
    pub mirror: bool,
    pub as_of: Option<i64>,
}

pub async fn check(state: &AppState) -> Health {
    let db_ok = db::ping(&state.pool).await;
    let mirror = state.config.mirror;
    Health { ok: db_ok, workers: state.workers.len(), db: db_ok, delivering: state.lanes.delivering(), mirror, as_of: mirror.then(|| state.snapshot.as_of()) }
}
