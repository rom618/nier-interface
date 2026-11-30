use crate::AppState;
use crate::db;

pub struct Health {
    pub ok: bool,
    pub workers: usize,
    pub db: bool,
}

pub async fn check(state: &AppState) -> Health {
    let db_ok = db::ping(&state.pool).await;
    Health { ok: db_ok, workers: state.workers.len(), db: db_ok }
}
