use crate::AppState;
use crate::db::topics as topics_q;
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use utoipa::ToSchema;

pub const NATIVE: &[(&str, &str, bool)] = &[
    ("compact", "Summarize the conversation to free context", false),
    ("clear", "Start a fresh conversation", false),
    ("status", "Show engine, model and usage", false),
    ("cost", "Show points spent in this topic", false),
    ("agents", "Browse sub-agents and background tasks", true),
    ("help", "Show all shortcuts", true),
    ("rewind", "Go back to an earlier message", true),
    ("resume", "Resume an earlier conversation", true),
    ("tasks", "Show the agent's checklist", true),
    ("context", "Show how full the context is", true),
    ("permissions", "Set the permission mode: default, accept edits, plan, auto", true),
    ("btw", "Ask a side question without adding it to the conversation", true),
    ("model", "Choose the model: opus, sonnet, haiku, fable, default", true),
    ("effort", "Choose the effort: low, medium, high, xhigh, max, default", true),
    ("auto-items", "Turn into items the questions and to-dos left in replies of this topic: on, off", false),
];

pub const BLOCKED: &[&str] = &[
    "config",
    "settings",
    "memory",
    "hooks",
    "mcp",
    "login",
    "logout",
    "doctor",
    "theme",
    "ide",
    "export",
    "plugin",
    "plugins",
    "statusline",
    "terminal-setup",
    "vim",
    "upgrade",
    "add-dir",
    "output-style",
    "privacy-settings",
    "keybindings",
    "exit",
    "quit",
    "bashes",
    "todos",
];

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

pub fn parse(text: &str) -> Option<(String, String)> {
    let rest = text.trim_start().strip_prefix('/')?;
    let end = rest.find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, ':' | '_' | '-'))).unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let (name, tail) = rest.split_at(end);
    if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
        return None;
    }
    Some((name.to_string(), tail.trim().to_string()))
}

pub fn is_native(name: &str) -> bool {
    NATIVE.iter().any(|(n, _, _)| *n == name)
}

pub fn is_blocked(name: &str) -> bool {
    BLOCKED.contains(&name)
}

pub fn check_message(text: &str) -> ServiceResult<()> {
    let Some((name, _)) = parse(text) else { return Ok(()) };
    if is_native(&name) {
        return Err(ServiceError::BadRequest(format!("/{name} is a Nier command")));
    }
    if is_blocked(&name) {
        return Err(ServiceError::BadRequest(format!("/{name} is not available in Nier: it opens a Claude Code dialog Nier cannot show")));
    }
    Ok(())
}

pub async fn list(state: &AppState, thread_id: i64) -> ServiceResult<Vec<CommandView>> {
    topics_q::get_thread(&state.pool, thread_id).await?.ok_or(ServiceError::NotFound)?;
    let mut out: Vec<CommandView> = NATIVE.iter().map(|(n, d, c)| CommandView { name: (*n).into(), desc: (*d).into(), kind: "nier".into(), client: *c }).collect();
    let skills = state.workers.get(thread_id).map(|r| r.status.lock().unwrap().skills.clone()).unwrap_or_default();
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
    let model = topic.model.clone().unwrap_or_else(|| state.config.default_model.clone());
    let effort = topic.effort.clone().or_else(|| Some(state.config.default_effort.clone())).filter(|e| !e.is_empty()).unwrap_or_else(|| "default".into());
    let (context, session) = match state.workers.get(thread_id) {
        Some(r) => {
            let s = r.status.lock().unwrap();
            (s.context_tokens, s.session_id.clone())
        }
        None => (0, None),
    };
    Ok(format!(
        "Engine {}, model {model}, effort {effort}, permission mode {}, context {context} tokens, session {}",
        topic.engine,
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
    match name {
        "compact" => {
            crate::services::workers::compact(state, thread_id, arg).await?;
            Ok(CommandOut { done: true, note: None })
        }
        "clear" => {
            crate::services::workers::clear_context(state, thread_id).await?;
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
