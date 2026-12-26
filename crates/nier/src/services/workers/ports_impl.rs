use super::*;
use crate::AppState;
use crate::error::ServiceResult;
use crate::services::model::event::{Append, EventView};
use crate::services::message::Origin;
use crate::services::ports::{Accepted, WorkerControl};

impl WorkerControl for AppState {
    async fn send_message(&self, thread_id: i64, text: &str) -> ServiceResult<EventView> {
        messages::send_message(self, thread_id, text).await
    }

    async fn send_message_ids(&self, thread_id: i64, text: &str, client_ids: &[String]) -> ServiceResult<(EventView, bool)> {
        messages::send_as_ids(self, thread_id, text, Origin::Person, None, client_ids).await
    }

    async fn send_with_context(&self, thread_id: i64, text: &str, context: &str) -> ServiceResult<EventView> {
        messages::send_with_context(self, thread_id, text, context).await
    }

    async fn send_from_app(&self, thread_id: i64, text: &str) -> ServiceResult<EventView> {
        messages::send_from_app(self, thread_id, text).await
    }

    async fn send_raw(&self, thread_id: i64, text: &str, event: Append) -> ServiceResult<EventView> {
        messages::send_raw(self, thread_id, text, event).await
    }

    async fn retire_thread(&self, thread_id: i64) {
        swap::retire_thread(self, thread_id).await
    }

    async fn stop_thread(&self, thread_id: i64) -> ServiceResult<()> {
        swap::stop_thread(self, thread_id).await
    }

    async fn restart_after_rewind(&self, thread_id: i64) -> ServiceResult<()> {
        crate::services::task_graph::after_rewind(self, thread_id).await?;
        control::restart_after_rewind(self, thread_id).await
    }

    async fn restart_resume(&self, thread_id: i64) -> ServiceResult<Restart> {
        control::restart_resume(self, thread_id).await
    }

    async fn swap_engine(&self, thread_id: i64, engine: Option<&str>) -> Result<Option<Summary>, SwapError> {
        match self.workers.get(thread_id) {
            Some(running) => swap::swap_to(self, &running, engine).await.map(Some),
            None => Ok(None),
        }
    }

    async fn busy(&self, thread_id: i64) -> bool {
        match self.workers.get(thread_id) {
            Some(running) => control::busy(self, &running).await,
            None => false,
        }
    }

    async fn has_open_tool_call(&self, thread_id: i64) -> bool {
        registry::has_open_tool_call(self, thread_id).await
    }

    async fn dialog_shown(&self, thread_id: i64) -> bool {
        control::dialog_shown(self, thread_id).await
    }

    async fn dialog_text(&self, thread_id: i64) -> ServiceResult<Option<String>> {
        control::dialog_text(self, thread_id).await
    }

    async fn dismiss_dialog(&self, thread_id: i64) -> ServiceResult<()> {
        control::dismiss_dialog(self, thread_id).await
    }

    async fn compact(&self, thread_id: i64, focus: Option<&str>) -> ServiceResult<()> {
        control::compact(self, thread_id, focus).await
    }

    async fn clear_context(&self, thread_id: i64) -> ServiceResult<()> {
        control::clear_context(self, thread_id).await
    }

    async fn hold_after_interrupt(&self, thread_id: i64, event_id: i64) -> ServiceResult<bool> {
        messages::hold_after_interrupt(self, thread_id, event_id).await
    }

    async fn settle_interrupt(&self, thread_id: i64, worker_id: i64, seen: i64) {
        control::settle_interrupt(self, thread_id, worker_id, seen).await
    }

    fn clear_hold(&self, thread_id: i64) {
        messages::clear_hold(self, thread_id)
    }

    async fn deliver_text(&self, thread_id: i64, text: &str) -> ServiceResult<()> {
        messages::deliver_text(self, thread_id, text).await
    }

    async fn accept_message(&self, thread_id: i64, text: &str, origin: Origin, context: Option<&str>, from_held: bool, client_ids: &[String]) -> ServiceResult<Accepted> {
        messages::accept_message(self, thread_id, text, origin, context, from_held, client_ids).await
    }

    async fn flush_held(&self, thread_id: i64) {
        crate::services::delivery::flush(self, thread_id).await
    }

    fn background_for_message(&self, thread_id: i64) {
        control::background_for_message(self, thread_id)
    }

    fn turn_active(&self, thread_id: i64) -> bool {
        self.workers.get(thread_id).is_some_and(|r| control::turn_active(&r))
    }

    fn active_threads(&self) -> Vec<i64> {
        self.workers.all().iter().filter(|r| control::turn_active(r)).map(|r| r.thread_id).collect()
    }

    fn note_disk_growth(&self, now: i64) {
        for running in self.workers.all() {
            running.apply(WorkerEvent::Growth, now);
        }
    }

    fn note_turn_closed(&self, thread_id: i64, now: i64) {
        if let Some(r) = self.workers.get(thread_id) {
            r.apply(WorkerEvent::TurnClosed, now);
        }
    }
}
