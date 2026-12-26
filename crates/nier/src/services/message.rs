use crate::error::{ServiceError, ServiceResult};

/// One message for the agent: the person's own words first, as a plain line the company judge reads as theirs, then Nier's notes under the app label. Typed, never pasted, so it stays plain in the transcript.
pub fn message_parts(own: &str, answers: Option<&str>, notes: &[&str]) -> String {
    let person = match answers {
        Some(a) => format!("{own}\n\n{a}"),
        None => own.to_string(),
    };
    if notes.is_empty() {
        person
    } else {
        format!("{person}\n\n{}", crate::engine::from_app(&notes.join("\n\n")))
    }
}

pub fn validate_message(text: &str) -> ServiceResult<()> {
    if text.trim().is_empty() {
        return Err(ServiceError::BadRequest("text is empty".into()));
    }
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(ServiceError::BadRequest("text is longer than 100000 bytes".into()));
    }
    check_message(text)
}

pub const MAX_MESSAGE_BYTES: usize = 100_000;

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
    ("roadmap", "Show the road map of the tasks", true),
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

pub use crate::services::model::event::Origin;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::APP_LABEL;

    #[test]
    fn the_persons_words_come_first_then_nier_notes_under_the_label_in_one_message() {
        assert_eq!(message_parts("go on", None, &[]), "go on");
        let sent = message_parts("Answer to question #4: Oui", Some("My answers in Nier:\n- Item #2: Done"), &["Question #4 was: \"Delete it?\"", "The items the person's answers refer to:\n- Item #2"]);
        assert_eq!(sent, format!("Answer to question #4: Oui\n\nMy answers in Nier:\n- Item #2: Done\n\n{APP_LABEL}\nQuestion #4 was: \"Delete it?\"\n\nThe items the person's answers refer to:\n- Item #2"));
        assert!(crate::engine::claude_code::adapter::typed(&sent));
    }
}
