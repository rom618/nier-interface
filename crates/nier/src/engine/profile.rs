use super::EngineKind;
use super::parse::LineParser;
use crate::config::Config;
use std::path::Path;

pub struct EngineProfile {
    pub kind: EngineKind,
    pub id: &'static str,
    pub label: &'static str,
    pub name_prefix: &'static str,
    pub capabilities: &'static [&'static str],
    pub efforts: &'static [&'static str],
    pub config_effort: bool,
    pub context_window: fn(&str) -> i64,
    pub parser: Option<fn() -> Box<dyn LineParser + Send>>,
    pub session_dirs: for<'a> fn(&'a Config) -> Vec<&'a Path>,
    pub default_model: fn(&Config) -> Option<String>,
    pub default_effort: fn(&Config) -> Option<String>,
}

pub const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
pub const PI_EFFORTS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];
pub const CODEX_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max", "ultra"];
pub const AGY_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];
pub const AGY_DEFAULT_EFFORT: &str = "high";
pub const FALLBACK_PREFIX: &str = "nier-";
pub const FALLBACK_WINDOW: i64 = 200_000;
const ONE_MILLION: i64 = 1_000_000;

pub fn fallback_window(model: &str) -> i64 {
    if model.contains("[1m]") { ONE_MILLION } else { FALLBACK_WINDOW }
}

fn claude_window(model: &str) -> i64 {
    super::claude_code::adapter::context_window(model, std::env::var("CLAUDE_CODE_DISABLE_1M_CONTEXT").is_ok_and(|v| v == "1"))
}

fn agy_window(_model: &str) -> i64 {
    1_048_576
}

fn claude_parser() -> Box<dyn LineParser + Send> {
    Box::new(super::claude_code::transcript::Parser::new())
}

fn pi_parser() -> Box<dyn LineParser + Send> {
    Box::new(super::pi::transcript::PiParser::new())
}

fn codex_parser() -> Box<dyn LineParser + Send> {
    Box::new(super::codex::CodexParser::new())
}

fn claude_dirs(c: &Config) -> Vec<&Path> {
    vec![c.claude_projects_dir.as_path()]
}

fn pi_dirs(c: &Config) -> Vec<&Path> {
    vec![c.pi_sessions_dir.as_path()]
}

fn codex_dirs(c: &Config) -> Vec<&Path> {
    c.codex_sessions_dirs.iter().map(|p| p.as_path()).collect()
}

fn no_dirs(_: &Config) -> Vec<&Path> {
    Vec::new()
}

static PROFILES: [EngineProfile; 4] = [
    EngineProfile {
        kind: EngineKind::ClaudeCode,
        id: "claude-code",
        label: "Claude Code",
        name_prefix: FALLBACK_PREFIX,
        capabilities: super::claude_code::adapter::CAPABILITIES,
        efforts: CLAUDE_EFFORTS,
        config_effort: true,
        context_window: claude_window,
        parser: Some(claude_parser),
        session_dirs: claude_dirs,
        default_model: |c| Some(c.default_model.clone()),
        default_effort: |c| Some(c.default_effort.clone()).filter(|e| !e.is_empty()),
    },
    EngineProfile {
        kind: EngineKind::Pi,
        id: "pi",
        label: "pi",
        name_prefix: "nier-pi-",
        capabilities: super::pi::CAPABILITIES,
        efforts: PI_EFFORTS,
        config_effort: false,
        context_window: fallback_window,
        parser: Some(pi_parser),
        session_dirs: pi_dirs,
        default_model: |c| c.pi_model.clone(),
        default_effort: |_| None,
    },
    EngineProfile {
        kind: EngineKind::Codex,
        id: "codex",
        label: "Codex",
        name_prefix: super::codex::app::NAME_PREFIX,
        capabilities: super::codex::CAPABILITIES,
        efforts: CODEX_EFFORTS,
        config_effort: false,
        context_window: fallback_window,
        parser: Some(codex_parser),
        session_dirs: codex_dirs,
        default_model: |c| c.codex_model.clone(),
        default_effort: |_| None,
    },
    EngineProfile {
        kind: EngineKind::Agy,
        id: "agy",
        label: "Antigravity",
        name_prefix: super::agy::app::NAME_PREFIX,
        capabilities: super::agy::CAPABILITIES,
        efforts: AGY_EFFORTS,
        config_effort: false,
        context_window: agy_window,
        parser: None,
        session_dirs: no_dirs,
        default_model: |c| c.agy_model.clone(),
        default_effort: |_| Some(AGY_DEFAULT_EFFORT.to_string()),
    },
];

pub fn profile(kind: EngineKind) -> &'static EngineProfile {
    &PROFILES[kind as usize]
}

pub fn profile_of(id: &str) -> Option<&'static EngineProfile> {
    EngineKind::parse(id).map(profile)
}

pub fn profiles() -> &'static [EngineProfile] {
    &PROFILES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_follow_kind_order() {
        for k in EngineKind::ALL {
            assert_eq!(profile(k).kind, k);
            assert_eq!(profile(k).id, k.id());
        }
        assert!(profile_of("unknown").is_none());
    }

    #[test]
    fn labels_and_prefixes_pin_old_outputs() {
        let got: Vec<(&str, &str)> = profiles().iter().map(|p| (p.label, p.name_prefix)).collect();
        assert_eq!(got, [("Claude Code", "nier-"), ("pi", "nier-pi-"), ("Codex", "nier-codex-"), ("Antigravity", "nier-agy-")]);
    }

    #[test]
    fn efforts_pin_old_outputs() {
        assert_eq!(profile(EngineKind::ClaudeCode).efforts, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(profile(EngineKind::Pi).efforts, ["off", "minimal", "low", "medium", "high", "xhigh", "max"]);
        assert_eq!(profile(EngineKind::Codex).efforts, ["low", "medium", "high", "xhigh", "max", "ultra"]);
        assert_eq!(profile(EngineKind::Agy).efforts, ["low", "medium", "high", "xhigh"]);
    }

    #[test]
    fn windows_pin_old_outputs() {
        assert_eq!(fallback_window("whatever"), 200_000);
        assert_eq!(fallback_window("x[1m]"), 1_000_000);
        assert_eq!((profile(EngineKind::Agy).context_window)("x"), 1_048_576);
        assert_eq!((profile(EngineKind::Pi).context_window)("x[1m]"), 1_000_000);
        assert_eq!((profile(EngineKind::Codex).context_window)("gpt"), 200_000);
        assert_eq!((profile(EngineKind::ClaudeCode).context_window)("claude-opus-4-6"), 200_000);
    }

    #[test]
    fn parsers_exist_except_agy() {
        let has: Vec<bool> = profiles().iter().map(|p| p.parser.is_some()).collect();
        assert_eq!(has, [true, true, true, false]);
    }
}
