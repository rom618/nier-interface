//! The open tasks of a topic in words, for the list tool and the bootstrap.

use crate::AppState;
use crate::db::items::ItemRow;
use crate::db::{item_links as lq, now_ms, tasks as tq};
use crate::error::ServiceResult;
use crate::services::bootstrap::TaskTool;
use crate::services::item_wait::is_over;
use crate::services::tasks::TaskLine;
use crate::util::text::clip_chars;

async fn line_of(state: &AppState, row: &ItemRow, now: i64) -> ServiceResult<String> {
    let before = lq::rows(&state.pool, &row.after()).await?;
    let locked = before.iter().any(|r| !is_over(r)) || row.not_before.is_some_and(|at| at > now);
    let word = match () {
        () if locked => "locked",
        () if row.task_state.as_deref() == Some("run") => "run",
        () => "ready",
    };
    let progress = row.progress.map(|p| format!(" {p}/{}", crate::services::tasks::PROGRESS_STEPS)).unwrap_or_default();
    let mut out = format!("#{} [{word}{progress}] {}", row.id, clip_chars(&row.text.split_whitespace().collect::<Vec<_>>().join(" "), 300));
    if !before.is_empty() {
        let links: Vec<String> = before.iter().map(|r| format!("#{}{}", r.id, if is_over(r) { " (done)" } else { "" })).collect();
        out.push_str(&format!("; after {}", links.join(", ")));
    }
    if let Some(at) = row.not_before {
        out.push_str(&format!("; from {}", crate::db::item_wake::local_label(&state.pool, at).await?));
    }
    if let Some(note) = &row.task_note {
        out.push_str(&format!("; note: {note}"));
    }
    Ok(out)
}

/// One line per open task of the topic; empty without one.
pub async fn lines(state: &AppState, topic_id: i64) -> ServiceResult<Vec<String>> {
    let now = now_ms();
    let mut out = Vec::new();
    for row in tq::open_of_topic(&state.pool, topic_id).await? {
        out.push(line_of(state, &row, now).await?);
    }
    Ok(out)
}

/// The open tasks the bootstrap lists apart from the open items, in the form the engine's list tool takes.
#[derive(Default)]
pub struct Listed {
    pub ids: Vec<i64>,
    pub lines: Vec<String>,
    pub open_tasks: Vec<TaskLine>,
}

pub async fn listed(state: &AppState, topic_id: i64, thread_id: i64, tool: TaskTool) -> ServiceResult<Listed> {
    Ok(match tool {
        TaskTool::None => Listed::default(),
        TaskTool::Graph => Listed { ids: tq::open_of_topic(&state.pool, topic_id).await?.iter().map(|r| r.id).collect(), lines: lines(state, topic_id).await?, open_tasks: Vec::new() },
        TaskTool::Steps => {
            let open_tasks = crate::services::tasks::open_for_thread(state, thread_id).await?;
            Listed { ids: open_tasks.iter().filter_map(|t| t.id.parse().ok()).collect(), lines: Vec::new(), open_tasks }
        }
    })
}
