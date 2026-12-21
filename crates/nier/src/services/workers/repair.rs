use crate::AppState;
use crate::db::events::{self as events_q, MissingEcho};
use crate::engine::{InputBox, Key};
use crate::services::bugs::{self, BugContext, BugKind};
use crate::services::conversation::{WHY_NOT_DELIVERED, publish};
use crate::services::delivery::{Job, enqueue};
use super::*;

const PREFIX_CHARS: usize = 40;

#[derive(Debug, Default, PartialEq)]
pub struct Repairs {
    pub repaired: usize,
    pub red: usize,
}

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    Enter,
    Resend,
    Foreign,
    Skip,
}

fn squash(text: &str) -> String {
    text.replace('\t', crate::engine::TAB).split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn plan_for(input: &InputBox, message: &str) -> Plan {
    match input {
        InputBox::Hidden | InputBox::Dialog => Plan::Skip,
        InputBox::Unreadable | InputBox::Busy => Plan::Resend,
        InputBox::Text(text) => {
            let (typed, wanted) = (squash(text), squash(message));
            let prefix: String = wanted.chars().take(PREFIX_CHARS).collect();
            if typed.is_empty() {
                Plan::Resend
            } else if !prefix.is_empty() && typed.starts_with(&prefix) {
                Plan::Enter
            } else {
                Plan::Foreign
            }
        }
    }
}

async fn make_red(state: &AppState, running: &Running, row: &MissingEcho, repair: &str) {
    let thread_id = running.thread_id;
    publish(state, thread_id, row.id, "failed", Some(WHY_NOT_DELIVERED)).await;
    let topic_id = crate::db::topics::get_thread(&state.pool, thread_id).await.ok().flatten().map(|t| t.topic_id).unwrap_or_default();
    tracing::warn!(target: "applog", component = "conversation", topic = topic_id, thread = thread_id, worker = running.worker_id, event = row.id, repair, "echo missing");
    let context = BugContext::default().with("thread_id", thread_id).with("topic_id", topic_id).with("event_id", row.id).with("repair", repair);
    bugs::report_each(state, BugKind::MessageNotDelivered, &format!("a message of thread {thread_id} was never read by the agent"), context).await;
}

pub async fn repair_thread(state: &AppState, running: &Running, now: i64, cutoff: i64) -> Repairs {
    let mut out = Repairs::default();
    let rows = events_q::missing_echo(&state.pool, running.thread_id, cutoff).await.unwrap_or_default();
    let patience = state.config.undelivered_secs * 1000;
    for row in rows {
        if let (Some(repair), Some(at)) = (row.repair.as_deref(), row.repair_at) {
            if now - at >= patience {
                make_red(state, running, &row, repair).await;
                out.red += 1;
                continue;
            }
            break;
        }
        let plan = plan_for(&state.engine.input_box(&running.handle).await, &row.text);
        let repair = match plan {
            Plan::Skip => {
                tracing::debug!(thread_id = running.thread_id, event_id = row.id, "input box not readable, repair kept for the next sweep");
                break;
            }
            Plan::Foreign => {
                make_red(state, running, &row, "foreign_text").await;
                out.red += 1;
                break;
            }
            Plan::Enter => {
                if let Err(e) = state.engine.press(&running.handle, Key::Enter).await {
                    tracing::warn!(error = %e, event_id = row.id, "Enter for a message with no echo failed");
                    break;
                }
                "enter"
            }
            Plan::Resend => {
                enqueue(state, running.thread_id, Job::Repair { event_id: row.id });
                "resend"
            }
        };
        tracing::info!(thread_id = running.thread_id, event_id = row.id, repair, "message with no echo repaired");
        if let Err(e) = events_q::set_repair(&state.pool, row.id, repair, now).await {
            bugs::report(state, BugKind::DbWriteFailed, None, &format!("repair mark not written: {e}")).await;
        }
        out.repaired += 1;
        break;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_follows_what_the_box_holds() {
        let msg = "please check the build output of the last deploy and tell me what failed";
        assert_eq!(plan_for(&InputBox::Text(String::new()), msg), Plan::Resend);
        assert_eq!(plan_for(&InputBox::Unreadable, msg), Plan::Resend);
        assert_eq!(plan_for(&InputBox::Busy, msg), Plan::Resend);
        assert_eq!(plan_for(&InputBox::Hidden, msg), Plan::Skip);
        assert_eq!(plan_for(&InputBox::Dialog, msg), Plan::Skip);
        assert_eq!(plan_for(&InputBox::Text(msg.into()), msg), Plan::Enter);
        assert_eq!(plan_for(&InputBox::Text("please check the build output of the\nlast deploy and tell me what failed".into()), msg), Plan::Enter);
        assert_eq!(plan_for(&InputBox::Text("something else the person typed in the terminal".into()), msg), Plan::Foreign);
        assert_eq!(plan_for(&InputBox::Text("short".into()), "short"), Plan::Enter);
    }
}
