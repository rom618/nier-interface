use crate::db::DbError;
use crate::db::Pool;
use crate::db::workers::{self as q, InsertOutcome};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum DbState {
    Warm,
    Stopping,
    Dead,
}

impl DbState {
    fn as_str(self) -> &'static str {
        match self {
            DbState::Warm => "warm",
            DbState::Stopping => "stopping",
            DbState::Dead => "dead",
        }
    }
}

pub(super) async fn insert(pool: &Pool, thread_id: i64, engine: &str, token_hash: &str, now: i64) -> Result<InsertOutcome, DbError> {
    q::insert(pool, thread_id, engine, token_hash, now).await
}

pub(super) async fn project(pool: &Pool, worker_id: i64, state: DbState) -> Result<(), DbError> {
    q::set_state(pool, worker_id, state.as_str()).await
}

pub(super) async fn session(pool: &Pool, worker_id: i64, session_id: &str) -> Result<(), DbError> {
    q::set_session(pool, worker_id, session_id).await
}

pub(super) async fn touch(pool: &Pool, worker_id: i64, now: i64) -> Result<(), DbError> {
    q::touch(pool, worker_id, now).await
}
