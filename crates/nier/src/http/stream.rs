use crate::AppState;
use crate::services::bugs::{self, BugKind};
use crate::services::stream::StreamMsg;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{self, Stream, StreamExt};
use std::convert::Infallible;
use tokio::sync::broadcast::error::RecvError;

#[utoipa::path(get, path = "/api/stream", responses((status = 200, description = "SSE: events named hello (first, build and api), event, worker, pending, button; data is the JSON of StreamMsg", content_type = "text/event-stream")))]
pub async fn get(State(state): State<AppState>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.bus.subscribe();
    let hello = StreamMsg::Hello { build: crate::BUILD_ID.to_string(), api: crate::API_VERSION, disk: state.disk.status().view() };
    let first = stream::once(async move { Ok(Event::default().event(hello.name()).json_data(&hello).unwrap_or_else(|_| Event::default().comment("encode error"))) });
    let stream = stream::unfold((rx, state), |(mut rx, state)| async move {
        loop {
            match rx.recv().await {
                Ok(msg) => {
                    let event = Event::default().event(msg.name()).json_data(&msg).unwrap_or_else(|_| Event::default().comment("encode error"));
                    return Some((Ok(event), (rx, state)));
                }
                Err(RecvError::Lagged(skipped)) => {
                    bugs::report(&state, BugKind::StreamStalled, None, &format!("a stream client lagged by {skipped} messages")).await;
                    return Some((Ok(Event::default().event("lagged").data(skipped.to_string())), (rx, state)));
                }
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(first.chain(stream)).keep_alive(KeepAlive::default())
}
