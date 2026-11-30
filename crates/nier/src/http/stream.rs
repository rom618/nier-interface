use crate::AppState;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{self, Stream};
use std::convert::Infallible;
use tokio::sync::broadcast::error::RecvError;

#[utoipa::path(get, path = "/api/stream", responses((status = 200, description = "SSE: events named event, worker, pending, button; data is the JSON of StreamMsg", content_type = "text/event-stream")))]
pub async fn get(State(state): State<AppState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.bus.subscribe();
    let stream = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(msg) => {
                    let event = Event::default().event(msg.name()).json_data(&msg).unwrap_or_else(|_| Event::default().comment("encode error"));
                    return Some((Ok(event), rx));
                }
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "stream client lagged");
                    return Some((Ok(Event::default().event("lagged").data(skipped.to_string())), rx));
                }
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}
