//! The tasks of a topic and what each comes after: every write is checked here and refused with the fix.

use crate::AppState;
use crate::db::items::ItemRow;
use crate::db::tasks::{TaskInsert, TaskWrite};
use crate::db::{item_links as lq, items as iq, now_ms, tasks as tq};
use crate::error::{ServiceError, ServiceResult};
use crate::services::item_wait::{self, is_over, numbers};
use crate::services::items;
use crate::services::task_list;

pub const MAX_TEXT: usize = 2000;
pub const NOTE_MAX: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Todo,
    Run,
    Done,
    Dropped,
}

impl Target {
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim() {
            "todo" | "pending" => Some(Target::Todo),
            "run" | "in_progress" => Some(Target::Run),
            "done" | "completed" => Some(Target::Done),
            "dropped" | "removed" | "deleted" => Some(Target::Dropped),
            _ => None,
        }
    }
}

/// What a write changes; an absent field keeps its value.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub state: Option<Target>,
    pub text: Option<String>,
    pub after: Option<Vec<i64>>,
    pub not_before: Option<Option<String>>,
    pub progress: Option<Option<u8>>,
    pub note: Option<Option<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct NewTask {
    pub topic_id: i64,
    pub thread_id: Option<i64>,
    pub text: String,
    pub after: Vec<i64>,
    pub not_before: Option<String>,
    pub run: bool,
    pub progress: Option<u8>,
    pub note: Option<String>,
    pub event_id: Option<i64>,
}

pub struct Outcome {
    pub row: ItemRow,
    /// Tasks this write left with nothing open before them.
    pub can_start: Vec<i64>,
}

fn bad(message: String) -> ServiceError {
    ServiceError::BadRequest(message)
}

fn text_of(text: &str) -> ServiceResult<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_TEXT {
        return Err(bad(format!("text must be 1 to {MAX_TEXT} characters")));
    }
    Ok(text.to_string())
}

fn note_of(note: Option<String>) -> Option<String> {
    note.map(|n| n.trim().chars().take(NOTE_MAX).collect::<String>()).filter(|n| !n.is_empty())
}

fn distinct(ids: &[i64]) -> Vec<i64> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    ids
}

async fn open_among(state: &AppState, ids: &[i64]) -> ServiceResult<Vec<ItemRow>> {
    Ok(lq::rows(&state.pool, ids).await?.into_iter().filter(|r| !is_over(r)).collect())
}

async fn refuse_locked(state: &AppState, who: &str, target: Target, after: &[i64]) -> ServiceResult<()> {
    let verb = match target {
        Target::Run => "start",
        Target::Done => "finish",
        _ => return Ok(()),
    };
    let open: Vec<i64> = open_among(state, after).await?.iter().map(|r| r.id).collect();
    if open.is_empty() {
        return Ok(());
    }
    Err(bad(format!("{who} cannot {verb}: {} still open. Finish that first, or drop the link with after: []", numbers(&open))))
}

pub async fn add(state: &AppState, new: NewTask) -> ServiceResult<ItemRow> {
    let text = text_of(&new.text)?;
    let after = distinct(&new.after);
    for id in &after {
        item_wait::check_link(state, None, Some(new.topic_id), *id).await?;
    }
    if new.run {
        refuse_locked(state, "the task", Target::Run, &after).await?;
    }
    let now = now_ms();
    let not_before = match &new.not_before {
        Some(date) => Some(item_wait::date_ms(state, date, now).await?),
        None => None,
    };
    let note = note_of(new.note);
    let short = items::short_of(&text);
    let insert = TaskInsert { topic_id: new.topic_id, thread_id: new.thread_id, text: &text, short: &short, run: new.run, progress: new.progress.map(i64::from), note: note.as_deref(), not_before, after: &after, event_id: new.event_id, origin: items::TASK_ORIGIN };
    let id = tq::insert(&state.pool, &insert, now).await?;
    let row = iq::get(&state.pool, id).await?.ok_or(ServiceError::NotFound)?;
    items::publish(state, row.clone()).await?;
    Ok(row)
}

/// The task `id` of the topic, dropped or done ones included.
pub async fn own(state: &AppState, topic_id: i64, id: i64) -> ServiceResult<ItemRow> {
    let row = iq::get(&state.pool, id).await?.filter(|r| r.is_task() && r.topic_id == Some(topic_id) && r.laposte_mid.is_none());
    row.ok_or_else(|| bad(format!("no task #{id} in this topic: task_list gives the ids")))
}

async fn links_of(state: &AppState, row: &ItemRow, wanted: &[i64]) -> ServiceResult<Vec<i64>> {
    let current = row.after();
    for id in wanted.iter().filter(|id| !current.contains(id)) {
        item_wait::check_link(state, Some(row.id), row.topic_id, *id).await?;
    }
    let mut after = item_wait::finished_of(state, &current).await?;
    after.extend_from_slice(wanted);
    Ok(distinct(&after))
}

fn closing(row: &ItemRow, target: Target, short: &str, note: Option<&str>) -> (String, Option<String>, Option<String>) {
    let ending = |state: &str, how: &str| {
        if row.state == state {
            return (row.state.clone(), row.closed_line.clone(), row.closed_by.clone());
        }
        let line = format!("{how} by the agent: {}", note.unwrap_or(short));
        (state.to_string(), Some(line), Some(iq::By::Agent.as_str().to_string()))
    };
    match target {
        Target::Done => ending("closed", "done"),
        Target::Dropped => ending("dismissed", "dropped"),
        Target::Todo | Target::Run => ("open".to_string(), None, None),
    }
}

/// Writes `change` on a task; `strict` refuses what breaks the order, the older engine tools are only checked for links.
pub async fn change(state: &AppState, row: &ItemRow, change: Change, strict: bool) -> ServiceResult<ItemRow> {
    let text = match &change.text {
        Some(t) => text_of(t)?,
        None => row.text.clone(),
    };
    let after = match &change.after {
        Some(wanted) => links_of(state, row, wanted).await?,
        None => row.after(),
    };
    if strict && let Some(target) = change.state {
        refuse_locked(state, &format!("#{}", row.id), target, &after).await?;
        if target == Target::Dropped {
            let next: Vec<i64> = lq::open_dependents(&state.pool, row.id).await?.iter().map(|r| r.id).collect();
            if !next.is_empty() {
                return Err(bad(format!("{} come after #{}: give each another after first, or drop it first", numbers(&next), row.id)));
            }
        }
    }
    let now = now_ms();
    let not_before = match &change.not_before {
        None => row.not_before,
        Some(None) => None,
        Some(Some(date)) => Some(item_wait::date_ms(state, date, now).await?),
    };
    let short = if text == row.text { row.short.clone() } else { items::short_of(&text) };
    let note = match change.note {
        Some(n) => note_of(n),
        None => row.task_note.clone(),
    };
    let (item_state, closed_line, closed_by) = match change.state {
        Some(target) => closing(row, target, &short, note.as_deref()),
        None => (row.state.clone(), row.closed_line.clone(), row.closed_by.clone()),
    };
    let run = match change.state {
        Some(Target::Run) => true,
        Some(Target::Todo) => false,
        _ => row.task_state.as_deref() == Some("run"),
    };
    let progress = match change.progress {
        Some(p) => p.map(i64::from),
        None => row.progress,
    };
    let write = TaskWrite { state: item_state, closed_line, closed_by, text, short, run, progress, note, not_before, after };
    if !tq::write(&state.pool, row.id, &row.state, &write, now).await? {
        return Err(ServiceError::Conflict("the task changed since you read it".into()));
    }
    let row = iq::get(&state.pool, row.id).await?.ok_or(ServiceError::NotFound)?;
    items::publish(state, row.clone()).await?;
    Ok(row)
}

async fn startable(state: &AppState, id: i64, now: i64) -> ServiceResult<Vec<i64>> {
    let mut out = Vec::new();
    for next in lq::open_dependents(&state.pool, id).await? {
        if next.is_task() && next.not_before.is_none_or(|at| at <= now) && open_among(state, &next.after()).await?.is_empty() {
            out.push(next.id);
        }
    }
    Ok(out)
}

pub async fn set(state: &AppState, topic_id: i64, id: i64, wanted: Change) -> ServiceResult<Outcome> {
    let row = own(state, topic_id, id).await?;
    let ended = matches!(wanted.state, Some(Target::Done | Target::Dropped));
    let row = change(state, &row, wanted, true).await?;
    let can_start = if ended { startable(state, row.id, now_ms()).await? } else { Vec::new() };
    Ok(Outcome { row, can_start })
}

/// What the answer to a write says about the order: the links, whether they wait for the person, the date.
async fn order_note(state: &AppState, row: &ItemRow) -> ServiceResult<String> {
    let mut out = String::new();
    let after = row.after();
    if !after.is_empty() {
        out.push_str(&format!(", after {}", numbers(&after)));
        let open = open_among(state, &after).await?;
        if open.iter().any(|r| !r.is_task()) {
            out.push_str(" (waits for the user)");
        } else if !open.is_empty() {
            out.push_str(" (locked)");
        }
    }
    if let Some(at) = row.not_before {
        out.push_str(&format!(", from {}", crate::db::item_wake::local_label(&state.pool, at).await?));
    }
    Ok(out)
}

pub async fn added_text(state: &AppState, row: &ItemRow) -> ServiceResult<String> {
    Ok(format!("#{} added{}", row.id, order_note(state, row).await?))
}

pub async fn set_text(state: &AppState, outcome: &Outcome, target: Option<Target>) -> ServiceResult<String> {
    let id = outcome.row.id;
    let mut out = match target {
        Some(Target::Done) => format!("#{id} done."),
        Some(Target::Dropped) => format!("#{id} dropped."),
        Some(Target::Run) => format!("#{id} running{}.", order_note(state, &outcome.row).await?),
        _ => format!("#{id} updated{}.", order_note(state, &outcome.row).await?),
    };
    if !outcome.can_start.is_empty() {
        out.push_str(&format!(" Can start now: {}", numbers(&outcome.can_start)));
    }
    Ok(out)
}

async fn topic_of(state: &AppState, thread_id: i64) -> ServiceResult<i64> {
    Ok(crate::db::topics::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?.topic_id)
}

pub async fn add_for_thread(state: &AppState, thread_id: i64, mut new: NewTask) -> ServiceResult<String> {
    new.topic_id = topic_of(state, thread_id).await?;
    new.thread_id = Some(thread_id);
    new.event_id = tq::last_event(&state.pool, thread_id).await?;
    let row = add(state, new).await?;
    added_text(state, &row).await
}

pub async fn set_for_thread(state: &AppState, thread_id: i64, id: i64, wanted: Change) -> ServiceResult<String> {
    let topic_id = topic_of(state, thread_id).await?;
    let target = wanted.state;
    let outcome = set(state, topic_id, id, wanted).await?;
    set_text(state, &outcome, target).await
}

pub async fn list_for_thread(state: &AppState, thread_id: i64) -> ServiceResult<String> {
    let lines = task_list::lines(state, topic_of(state, thread_id).await?).await?;
    Ok(if lines.is_empty() { "no open tasks".into() } else { lines.join("\n") })
}

/// The tasks made in a rewound part of a conversation are dropped.
pub async fn after_rewind(state: &AppState, thread_id: i64) -> ServiceResult<()> {
    for id in tq::dismiss_rewound(&state.pool, thread_id, now_ms()).await? {
        if let Some(row) = iq::get(&state.pool, id).await? {
            items::publish(state, row).await?;
        }
    }
    crate::services::tasks::publish(state, thread_id).await;
    Ok(())
}
