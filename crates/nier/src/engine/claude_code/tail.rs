use super::transcript::Tailer;
use crate::engine::common::rt::Feed;
use crate::engine::{EngineEvent, EngineEventKind};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;

const CHUNK_BYTES: u64 = 1 << 20;

/// Where a tail starts: reading from `At`, or restoring the state from the start of the file up to `from` and then catching up to the end the file has now.
pub(super) enum TailStart {
    At(u64),
    CatchUp { from: u64 },
}

fn saved_position(file: &Path, session: &str, len: u64) -> Option<u64> {
    let text = std::fs::read_to_string(file).ok()?;
    let (saved_session, offset) = text.trim().split_once(' ')?;
    let offset: u64 = offset.parse().ok()?;
    (saved_session == session && offset <= len).then_some(offset)
}

/// The byte offset a re-attached tail resumes from, with the reason: the saved position, else the start of the line of the last stored event, else the start of the file.
pub(super) fn resume_point(path: &Path, followed: &Path, session: &str, last_stored: Option<&str>) -> std::io::Result<(u64, &'static str)> {
    let len = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, "no transcript yet")),
        Err(e) => return Err(e),
    };
    if let Some(offset) = saved_position(followed, session, len) {
        return Ok((offset, "saved position"));
    }
    let Some(uuid) = last_stored else { return Ok((0, "nothing stored for this session")) };
    Ok(match super::transcript::line_start_of_uuid(path, uuid)? {
        Some(offset) => (offset, "line of the last stored event"),
        None => (0, "the last stored event is not in this transcript"),
    })
}

async fn send_followed(tx: &mpsc::Sender<EngineEvent>, events: Vec<EngineEvent>, tailer: &Tailer, reported: &mut u64) -> bool {
    for e in events {
        if tx.send(e).await.is_err() {
            return false;
        }
    }
    let consumed = tailer.consumed();
    if consumed > *reported {
        *reported = consumed;
        return tx.send(EngineEvent::new(None, EngineEventKind::Followed { offset: consumed })).await.is_ok();
    }
    true
}

async fn read_until(tx: &mpsc::Sender<EngineEvent>, tailer: &mut Tailer, limit: u64, reported: &mut u64) -> bool {
    while tailer.read_offset() < limit {
        let before = tailer.read_offset();
        match tailer.poll_to((before + CHUNK_BYTES).min(limit)) {
            Ok(events) => {
                if !send_followed(tx, events, tailer, reported).await {
                    return false;
                }
            }
            Err(e) => {
                let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: e.to_string() })).await;
                return true;
            }
        }
        if tailer.read_offset() == before {
            return true;
        }
        tokio::task::yield_now().await;
    }
    true
}

async fn catch_up(tx: &mpsc::Sender<EngineEvent>, tailer: &mut Tailer, path: &Path, from: u64, reported: &mut u64) -> bool {
    let until = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if tx.send(EngineEvent::new(None, EngineEventKind::CatchUp { restore_until: from, until })).await.is_err() {
        return false;
    }
    read_until(tx, tailer, from, reported).await && read_until(tx, tailer, until, reported).await && tx.send(EngineEvent::new(None, EngineEventKind::CaughtUp)).await.is_ok()
}

pub(super) fn spawn(feed: &Feed, path: PathBuf, start: TailStart, poll: Duration) {
    let (tx, rx) = mpsc::channel(1024);
    feed.set_rx(rx);
    let task = tokio::spawn(async move {
        let mut tailer = match &start {
            TailStart::At(offset) => Tailer::starting_at(path.clone(), *offset),
            TailStart::CatchUp { .. } => Tailer::new(path.clone()),
        };
        let mut reported = tailer.consumed();
        if let TailStart::CatchUp { from } = start
            && !catch_up(&tx, &mut tailer, &path, from, &mut reported).await
        {
            return;
        }
        let mut failing = false;
        loop {
            match tailer.poll() {
                Ok(events) => {
                    failing = false;
                    if !send_followed(&tx, events, &tailer, &mut reported).await {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    if !failing {
                        failing = true;
                        let _ = tx.send(EngineEvent::new(None, EngineEventKind::Unreadable { message: e.to_string() })).await;
                    }
                }
            }
            if tx.is_closed() {
                return;
            }
            tokio::time::sleep(poll).await;
        }
    });
    feed.set_task(task);
}
