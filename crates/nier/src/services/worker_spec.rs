use crate::AppState;
use crate::db::topics as q;
use crate::engine::profile_of;

pub fn claude_mode(mode: &str) -> &str {
    match mode {
        "accept edits" => "acceptEdits",
        other => other,
    }
}

pub const AUTO_OFF_NOTICE: &str = "Auto mode is off with the external permission judge: this agent runs in Default mode and the judge answers its tool permissions.";

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    None,
    AutoOff,
    Unchecked,
}

pub fn unchecked_notice(label: &str) -> String {
    format!("{label} runs in Auto: nothing checks its commands, neither Nier nor the permission judge.")
}

pub fn guarded_notice(label: &str) -> String {
    format!("{label} runs in Auto: it approves every action itself, and only the guard hook checks them.")
}

pub fn unchecked_text(state: &AppState, engine: &str) -> String {
    let label = engine_label(engine);
    if profile_of(engine).is_some_and(|p| (p.guarded)(&state.config)) { guarded_notice(label) } else { unchecked_notice(label) }
}

pub fn worker_mode<'a>(state: &AppState, topic: &'a q::TopicRow, engine: &str) -> (&'a str, Notice) {
    if !state.engine.has(engine, "permission_modes") {
        return ("auto", Notice::Unchecked);
    }
    if topic.perm_mode == "auto" && state.config.permission_judge == crate::config::PermissionJudge::External {
        return ("default", Notice::AutoOff);
    }
    (claude_mode(&topic.perm_mode), Notice::None)
}

pub fn effective_model(state: &AppState, thread: &q::ThreadRow) -> Option<String> {
    thread.model.clone().or_else(|| profile_of(&thread.engine).and_then(|p| (p.default_model)(&state.config)))
}

pub fn effective_effort(state: &AppState, thread: &q::ThreadRow) -> Option<String> {
    thread.effort.clone().or_else(|| Some(state.config.default_effort.clone()).filter(|e| profile_of(&thread.engine).is_some_and(|p| p.config_effort) && !e.is_empty()))
}

pub fn engine_label(name: &str) -> &'static str {
    profile_of(name).map_or("unknown engine", |p| p.label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_mapping() {
        assert_eq!(claude_mode("accept edits"), "acceptEdits");
        assert_eq!(claude_mode("plan"), "plan");
    }
}
