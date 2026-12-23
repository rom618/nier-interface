use crate::error::{ServiceError, ServiceResult};
use crate::services::model::event::{Append, EventView, Origin};
use crate::services::model::turn::TurnReply;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Summary {
    Written,
    Missing,
}

#[derive(Debug)]
pub enum SwapError {
    Busy(&'static str),
    Failed(ServiceError),
}

impl std::fmt::Display for SwapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SwapError::Busy(why) => f.write_str(why),
            SwapError::Failed(e) => e.fmt(f),
        }
    }
}

impl From<crate::db::DbError> for SwapError {
    fn from(e: crate::db::DbError) -> Self {
        SwapError::Failed(e.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    NoWorker,
    Now,
    AfterTurn,
    NextStart,
}

impl From<SwapError> for ServiceError {
    fn from(e: SwapError) -> Self {
        match e {
            SwapError::Failed(e) => e,
            refused => ServiceError::Conflict(refused.to_string()),
        }
    }
}

pub fn not_stopped(who: &str, e: ServiceError) -> ServiceError {
    match e {
        ServiceError::Conflict(why) => ServiceError::Conflict(format!("{who} could not be stopped: {why}")),
        e => e,
    }
}

pub struct Accepted {
    pub event: EventView,
    pub sent_text: String,
    pub outbox: Option<Vec<crate::db::items::ItemRow>>,
    pub duplicate: bool,
}

#[allow(async_fn_in_trait)]
pub trait WorkerControl {
    async fn send_message(&self, thread_id: i64, text: &str) -> ServiceResult<EventView>;
    async fn send_message_ids(&self, thread_id: i64, text: &str, client_ids: &[String]) -> ServiceResult<(EventView, bool)>;
    async fn send_with_context(&self, thread_id: i64, text: &str, context: &str) -> ServiceResult<EventView>;
    async fn send_from_app(&self, thread_id: i64, text: &str) -> ServiceResult<EventView>;
    async fn send_raw(&self, thread_id: i64, text: &str, event: Append) -> ServiceResult<EventView>;
    async fn retire_thread(&self, thread_id: i64);
    async fn stop_thread(&self, thread_id: i64) -> ServiceResult<()>;
    async fn restart_after_rewind(&self, thread_id: i64) -> ServiceResult<()>;
    async fn restart_resume(&self, thread_id: i64) -> ServiceResult<Restart>;
    async fn swap_engine(&self, thread_id: i64, engine: Option<&str>) -> Result<Option<Summary>, SwapError>;
    async fn busy(&self, thread_id: i64) -> bool;
    async fn has_open_tool_call(&self, thread_id: i64) -> bool;
    async fn dialog_shown(&self, thread_id: i64) -> bool;
    async fn dialog_text(&self, thread_id: i64) -> ServiceResult<Option<String>>;
    async fn dismiss_dialog(&self, thread_id: i64) -> ServiceResult<()>;
    async fn compact(&self, thread_id: i64, focus: Option<&str>) -> ServiceResult<()>;
    async fn clear_context(&self, thread_id: i64) -> ServiceResult<()>;
    async fn hold_after_interrupt(&self, thread_id: i64, event_id: i64) -> ServiceResult<bool>;
    async fn settle_interrupt(&self, thread_id: i64, worker_id: i64, seen: i64);
    fn clear_hold(&self, thread_id: i64);
    async fn deliver_text(&self, thread_id: i64, text: &str) -> ServiceResult<()>;
    async fn accept_message(&self, thread_id: i64, text: &str, origin: Origin, context: Option<&str>, from_held: bool, client_ids: &[String]) -> ServiceResult<Accepted>;
    async fn flush_held(&self, thread_id: i64);
    fn background_for_message(&self, thread_id: i64);
    fn turn_active(&self, thread_id: i64) -> bool;
    fn active_threads(&self) -> Vec<i64>;
    fn note_disk_growth(&self, now: i64);
    fn note_turn_closed(&self, thread_id: i64, now: i64);
}

pub trait TurnHooks {
    fn after_turn(&self, thread_id: i64, reply: TurnReply);
}
