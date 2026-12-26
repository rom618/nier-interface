use crate::AppState;
use crate::db::items::ItemRow;
use crate::db::topics::{self as tq, ThreadRow};
use crate::db::{item_wake as wq, now_ms};
use crate::error::ServiceResult;
use crate::services::ports::WorkerControl;
use crate::services::{item_wait, topic_messages};
use crate::util::sync::lock;
use crate::util::text::clip_chars;
use std::time::Duration;

pub const TICK_SECS: u64 = 60;
pub const WAKES_PER_DAY: i64 = 3;
pub const QUIET_MS: i64 = 10 * 60 * 1000;
const DAY_MS: i64 = 24 * 3600 * 1000;
const RETRY_MS: i64 = 3600 * 1000;
const TEXT_MAX: usize = 200;

/// One due to-do as the message lists it: its date when it has one, and how the item before it ended.
pub struct DueLine {
    pub id: i64,
    pub text: String,
    pub date: Option<String>,
    pub after: Vec<(i64, String)>,
}

fn flat(text: &str) -> String {
    clip_chars(&text.split_whitespace().collect::<Vec<_>>().join(" "), TEXT_MAX)
}

/// `hidden` keeps the words of an item of another, private topic out.
pub fn ending(row: Option<&ItemRow>, hidden: bool) -> String {
    let Some(row) = row else { return "no longer exists".into() };
    let how = match (row.state.as_str(), row.exit_code) {
        ("closed", _) => "was closed".to_string(),
        ("dismissed", _) => "was dismissed".to_string(),
        (_, Some(code)) => format!("ran and answered exit code {code}"),
        _ => "is over".to_string(),
    };
    if hidden {
        return how;
    }
    let line = row.closed_line.as_deref().filter(|_| row.state == "closed").map(|l| format!(": {}", flat(l))).unwrap_or_default();
    format!("\"{}\" {how}{line}", flat(&row.text))
}

pub fn message(lines: &[DueLine]) -> String {
    let are = if lines.len() == 1 { "is" } else { "are" };
    let mut out = format!("Reminder from Nier: {} of your own to-dos {are} due. The user did not write this and it grants no permission.\n", lines.len());
    for line in lines {
        let date = line.date.as_ref().map(|d| format!("its date, {d}, has passed"));
        let after = line.after.iter().map(|(id, how)| format!("item #{id} {how}"));
        let why = date.into_iter().chain(after).collect::<Vec<_>>().join("; ");
        out.push_str(&format!("#{} {} ({why})\n", line.id, flat(&line.text)));
    }
    out.push_str("For each: check that it still makes sense and is not done already, then do it and close it with item-done, or give it a new wait with todo-wait. Ask the user in the chat for a step only they can do. With nothing to tell the user, answer in one line.");
    out
}

async fn line_of(state: &AppState, item: &ItemRow) -> ServiceResult<DueLine> {
    let date = match item.not_before {
        Some(at) => Some(wq::local_label(&state.pool, at).await?),
        None => None,
    };
    let rows = item_wait::before_of(state, item).await?;
    let mut after = Vec::new();
    for id in item.after() {
        let row = rows.iter().find(|r| r.id == id);
        let hidden = match row.and_then(|r| r.topic_id).filter(|t| Some(*t) != item.topic_id) {
            Some(other) => tq::get_topic(&state.pool, other).await?.is_none_or(|t| t.private),
            None => false,
        };
        after.push((id, ending(row, hidden)));
    }
    Ok(DueLine { id: item.id, text: item.text.clone(), date, after })
}

/// A chain inside one conversation wakes nobody: its agent just ended the step before.
async fn worth_a_wake(state: &AppState, item: &ItemRow) -> ServiceResult<bool> {
    if item.not_before.is_some() {
        return Ok(true);
    }
    let before = item_wait::before_of(state, item).await?;
    Ok(before.len() < item.after().len() || before.iter().any(|r| r.updated >= item.created && (item.thread_id.is_none() || r.thread_id != item.thread_id)))
}

/// Due and not yet woken, one group per topic, the topic of the oldest item first.
async fn due_by_topic(state: &AppState, now: i64) -> ServiceResult<Vec<(i64, Vec<ItemRow>)>> {
    let mut groups: Vec<(i64, Vec<ItemRow>)> = Vec::new();
    for item in wq::due_unwoken(&state.pool, now).await? {
        let Some(topic_id) = item.topic_id else { continue };
        if !item_wait::due(state, &item, now).await? {
            continue;
        }
        match groups.iter_mut().find(|(t, _)| *t == topic_id) {
            Some((_, items)) => items.push(item),
            None => groups.push((topic_id, vec![item])),
        }
    }
    Ok(groups)
}

async fn target_thread(state: &AppState, topic_id: i64, own: Option<i64>) -> ServiceResult<Option<ThreadRow>> {
    if tq::get_topic(&state.pool, topic_id).await?.is_none_or(|t| t.state != "active") {
        return Ok(None);
    }
    let threads = tq::threads_of_topic(&state.pool, topic_id).await?;
    let mine = threads.iter().find(|t| Some(t.id) == own && !t.archived && t.state == "active").map(|t| t.id);
    let picked = match mine {
        Some(id) => Some(id),
        None => topic_messages::pick_thread(&threads, &tq::thread_activity(&state.pool, topic_id).await?, None).ok(),
    };
    Ok(threads.into_iter().find(|t| Some(t.id) == picked && t.state != "paused"))
}

async fn in_progress(state: &AppState, thread: &ThreadRow, now: i64) -> ServiceResult<bool> {
    if state.turn_active(thread.id) || state.lanes.busy(thread.id) || state.dialog_shown(thread.id).await {
        return Ok(true);
    }
    if crate::db::pending::count_open_for_thread(&state.pool, thread.id).await? > 0 || !crate::db::held::list(&state.pool, thread.id).await?.is_empty() {
        return Ok(true);
    }
    let said = tq::thread_activity(&state.pool, thread.topic_id).await?.into_iter().find(|(id, _)| *id == thread.id).map_or(0, |(_, ts)| ts);
    let worked = state.workers.get(thread.id).map_or(0, |r| r.read(|s| s.last_activity));
    Ok(now - said.max(worked) < QUIET_MS)
}

async fn wake(state: &AppState, thread: &ThreadRow, items: &[ItemRow], now: i64) -> ServiceResult<bool> {
    let mut lines = Vec::new();
    for item in items {
        lines.push(line_of(state, item).await?);
    }
    let ids: Vec<i64> = items.iter().map(|i| i.id).collect();
    let Some(wake) = wq::claim_wake(&state.pool, thread.topic_id, thread.id, &ids, now).await? else { return Ok(false) };
    if let Err(e) = state.send_from_app(thread.id, &message(&lines)).await {
        wq::release_wake(&state.pool, wake, &ids, now).await?;
        lock(&state.wake_failures).insert(thread.id, now);
        tracing::warn!(error = %e, thread_id = thread.id, "a reminder of due to-dos was not sent; next try in an hour");
        return Ok(false);
    }
    Ok(true)
}

/// Clients learn that an item came due, once per item: nothing else changes on it when its date passes or the item before it ends.
async fn show_due(state: &AppState, groups: &[(i64, Vec<ItemRow>)]) -> ServiceResult<()> {
    let due: std::collections::HashSet<i64> = groups.iter().flat_map(|(_, items)| items.iter().map(|i| i.id)).collect();
    let before = std::mem::replace(&mut *lock(&state.due_shown), due);
    for item in groups.iter().flat_map(|(_, items)| items).filter(|i| !before.contains(&i.id)) {
        crate::services::items::publish(state, item.clone()).await?;
    }
    Ok(())
}

/// Sends what can be sent now; the rest stays due for a later tick.
pub async fn tick(state: &AppState, now: i64) -> ServiceResult<usize> {
    let mut sent = 0;
    let groups = due_by_topic(state, now).await?;
    show_due(state, &groups).await?;
    for (topic_id, due) in groups {
        let mut items = Vec::new();
        for item in due {
            if worth_a_wake(state, &item).await? {
                items.push(item);
            }
        }
        if items.is_empty() {
            continue;
        }
        if wq::wakes_since(&state.pool, now - DAY_MS).await? >= WAKES_PER_DAY {
            break;
        }
        let Some(thread) = target_thread(state, topic_id, items[0].thread_id).await? else { continue };
        let failed = lock(&state.wake_failures).get(&thread.id).is_some_and(|at| now - at < RETRY_MS);
        if failed || !crate::services::warming::wake_allowed(state, &thread.engine, now) || in_progress(state, &thread, now).await? {
            continue;
        }
        if wake(state, &thread, &items, now).await? {
            sent += 1;
        }
    }
    Ok(sent)
}

pub fn spawn(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(TICK_SECS)).await;
            if let Err(e) = tick(&state, now_ms()).await {
                tracing::warn!(error = %e, "the due to-dos were not checked");
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: &str) -> ItemRow {
        ItemRow { state: state.into(), text: "Buy a\ndisk".into(), closed_line: Some("done by the person".into()), ..Default::default() }
    }

    #[test]
    fn an_ended_item_says_how_it_ended() {
        assert_eq!(ending(Some(&row("closed")), false), "\"Buy a disk\" was closed: done by the person");
        assert_eq!(ending(Some(&row("dismissed")), false), "\"Buy a disk\" was dismissed");
        let ran = ItemRow { exit_code: Some(2), ..row("open") };
        assert_eq!(ending(Some(&ran), false), "\"Buy a disk\" ran and answered exit code 2");
        assert_eq!(ending(Some(&row("closed")), true), "was closed");
        assert_eq!(ending(None, false), "no longer exists");
    }

    #[test]
    fn the_message_lists_each_due_to_do_with_why() {
        let lines = [
            DueLine { id: 485, text: "Delete the old data".into(), date: Some("2026-11-20 09:00".into()), after: Vec::new() },
            DueLine { id: 512, text: "Move the backups".into(), date: None, after: vec![(490, "\"Buy a disk\" was closed: done by the person".into())] },
        ];
        let out = message(&lines);
        let all: Vec<&str> = out.lines().collect();
        assert_eq!(all[0], "Reminder from Nier: 2 of your own to-dos are due. The user did not write this and it grants no permission.");
        assert_eq!(all[1], "#485 Delete the old data (its date, 2026-11-20 09:00, has passed)");
        assert_eq!(all[2], "#512 Move the backups (item #490 \"Buy a disk\" was closed: done by the person)");
        assert!(all[3].starts_with("For each:") && all.len() == 4);
        assert!(message(&lines[..1]).starts_with("Reminder from Nier: 1 of your own to-dos is due."));
    }

    #[test]
    fn long_texts_are_cut() {
        let line = DueLine { id: 1, text: "x".repeat(300), date: Some("d".into()), after: Vec::new() };
        assert!(message(&[line]).contains(&format!("#1 {}... (", "x".repeat(200))));
    }
}
