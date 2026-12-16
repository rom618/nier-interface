use crate::AppState;
pub use crate::services::message::{BLOCKED, NATIVE, check_message, is_blocked, is_native, parse};
use crate::db::topics as topics_q;
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use utoipa::ToSchema;
use crate::services::ports::WorkerControl;

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CommandView {
    pub name: String,
    pub desc: String,
    pub kind: String,
    pub client: bool,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CommandOut {
    pub done: bool,
    pub note: Option<String>,
}

pub async fn list(state: &AppState, thread_id: i64) -> ServiceResult<Vec<CommandView>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let mut out: Vec<CommandView> = NATIVE.iter().map(|(n, d, c)| CommandView { name: (*n).into(), desc: (*d).into(), kind: "nier".into(), client: *c }).collect();
    let skills = state.workers.get(thread_id).map(|r| r.read(|s| s.skills.clone())).unwrap_or_default();
    for (name, desc) in skills {
        if is_native(&name) || is_blocked(&name) || out.iter().any(|c| c.name == name) {
            continue;
        }
        out.push(CommandView { name, desc, kind: "skill".into(), client: false });
    }
    Ok(out)
}

async fn status_note(state: &AppState, thread_id: i64) -> ServiceResult<String> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let topic = topics_q::get_topic(&state.pool, thread.topic_id).await?.ok_or(ServiceError::NotFound)?;
    let model = crate::services::worker_spec::effective_model(state, &thread).unwrap_or_else(|| "default".into());
    let effort = crate::services::worker_spec::effective_effort(state, &thread).unwrap_or_else(|| "default".into());
    let (context, session) = match state.workers.get(thread_id) {
        Some(r) => (crate::services::live::context_tokens(state, &r).await, r.read(|s| s.session_id.clone())),
        None => (0, None),
    };
    Ok(format!(
        "Engine {}, model {model}, effort {effort}, permission mode {}, context {context} tokens, session {}",
        thread.engine,
        topic.perm_mode,
        session.unwrap_or_else(|| "none yet".into())
    ))
}

async fn cost_note(state: &AppState, thread_id: i64) -> ServiceResult<String> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    match state.usage.topic_cost(state, thread.topic_id, crate::db::now_ms()).await {
        Ok(crate::services::usage::TopicCost::Points(points)) => Ok(format!("This topic cost {} points", points.round() as i64)),
        Ok(crate::services::usage::TopicCost::Share { account_pct, eur }) => Ok(format!("This topic cost {account_pct:.1}% of an account, {eur:.2} EUR over the last {} days", crate::services::stats::TOPIC_COST_DAYS)),
        Err(_) => Ok("The cost is not available right now".into()),
    }
}

pub async fn run(state: &AppState, thread_id: i64, name: &str, arg: Option<&str>) -> ServiceResult<CommandOut> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    if is_blocked(name) {
        return Err(ServiceError::BadRequest(format!("/{name} is not available in Nier: it opens a Claude Code dialog Nier cannot show")));
    }
    if matches!(name, "compact" | "clear") && crate::services::pending_overtake::has_open(state, thread_id).await? {
        return Err(ServiceError::Conflict("answer or close the form first".into()));
    }
    match name {
        "compact" => {
            state.compact(thread_id, arg).await?;
            Ok(CommandOut { done: true, note: None })
        }
        "clear" => {
            state.clear_context(thread_id).await?;
            Ok(CommandOut { done: true, note: None })
        }
        "status" => Ok(CommandOut { done: true, note: Some(status_note(state, thread_id).await?) }),
        "cost" => Ok(CommandOut { done: true, note: Some(cost_note(state, thread_id).await?) }),
        "auto-items" => Ok(CommandOut { done: true, note: Some(crate::services::auto_items::set(state, thread_id, arg.unwrap_or("")).await?) }),
        other if is_native(other) => Err(ServiceError::BadRequest(format!("/{other} is handled by the app, not by the server"))),
        other => Err(ServiceError::BadRequest(format!("/{other} is not a Nier command; send it as a message"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_splits_name_and_rest() {
        assert_eq!(parse("/compact keep the numbers"), Some(("compact".into(), "keep the numbers".into())));
        assert_eq!(parse("/ciel"), Some(("ciel".into(), String::new())));
        assert_eq!(parse("/a:b_c-d x"), Some(("a:b_c-d".into(), "x".into())));
        assert_eq!(parse("not a command"), None);
        assert_eq!(parse("/"), None);
        assert_eq!(parse("/usr/bin/ls"), None);
        assert_eq!(parse("/Upper"), None);
    }

    #[test]
    fn memory_is_refused_with_its_reason() {
        let e = check_message("/memory").unwrap_err();
        assert!(matches!(e, ServiceError::BadRequest(ref m) if m.contains("/memory is not available in Nier") && m.contains("dialog")), "{e}");
    }

    #[test]
    fn a_skill_passes_as_a_message() {
        assert!(check_message("/ciel review the issues").is_ok());
        assert!(check_message("/some-unknown-thing").is_ok());
        assert!(check_message("plain text with /memory inside").is_ok());
        assert!(check_message("/path/to/file is broken").is_ok());
    }

    #[test]
    fn compact_text_cannot_be_sent_as_a_message() {
        let e = check_message("/compact keep it short").unwrap_err();
        assert!(matches!(e, ServiceError::BadRequest(ref m) if m == "/compact is a Nier command"), "{e}");
        assert!(check_message("  /clear").is_err());
    }

    #[test]
    fn native_and_blocked_lists_do_not_overlap() {
        for (n, _, _) in NATIVE {
            assert!(!is_blocked(n), "{n}");
        }
    }
}
