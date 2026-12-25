use super::EngineKind;
use super::parse::LineParser;
use crate::config::Config;
use serde_json::Value;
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
    pub provider_prefixed_models: bool,
    pub free_model_ids: bool,
    pub projects_layout: bool,
    pub trust_dialog: bool,
    pub bare_uuids: bool,
    pub reads_context: bool,
    pub mirrors_history: bool,
    pub records_sessions: bool,
    pub guarded: fn(&Config) -> bool,
    pub message_line: fn(&Value) -> bool,
}

pub const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
pub const PI_EFFORTS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];
pub const CODEX_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max", "ultra"];
pub const AGY_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];
pub const AGY_DEFAULT_EFFORT: &str = "medium";

/// The agy model id without its trailing effort level (`gemini-4-neon-medium` gives `gemini-4-neon`).
pub fn agy_base_model(id: &str) -> &str {
    AGY_EFFORTS.iter().find_map(|e| id.strip_suffix(e).and_then(|b| b.strip_suffix('-'))).unwrap_or(id)
}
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

fn claude_message_line(v: &Value) -> bool {
    let kind = v.get("type").and_then(Value::as_str).unwrap_or_default();
    matches!(kind, "user" | "assistant") && v.get("isMeta").and_then(Value::as_bool) != Some(true)
}

fn pi_message_line(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str).unwrap_or_default() == "message"
}

fn unguarded(_: &Config) -> bool {
    false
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
        provider_prefixed_models: false,
        free_model_ids: true,
        projects_layout: true,
        trust_dialog: true,
        bare_uuids: true,
        reads_context: true,
        mirrors_history: true,
        records_sessions: true,
        guarded: unguarded,
        message_line: claude_message_line,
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
        provider_prefixed_models: true,
        free_model_ids: false,
        projects_layout: false,
        trust_dialog: false,
        bare_uuids: false,
        reads_context: false,
        mirrors_history: true,
        records_sessions: true,
        guarded: unguarded,
        message_line: pi_message_line,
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
        provider_prefixed_models: false,
        free_model_ids: false,
        projects_layout: false,
        trust_dialog: false,
        bare_uuids: false,
        reads_context: false,
        mirrors_history: false,
        records_sessions: true,
        guarded: unguarded,
        message_line: claude_message_line,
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
        provider_prefixed_models: false,
        free_model_ids: false,
        projects_layout: false,
        trust_dialog: false,
        bare_uuids: false,
        reads_context: false,
        mirrors_history: false,
        records_sessions: false,
        guarded: |c| c.agy_guard.is_some(),
        message_line: claude_message_line,
    },
];

pub fn profile(kind: EngineKind) -> &'static EngineProfile {
    &PROFILES[kind as usize]
}

pub fn profile_of(id: &str) -> Option<&'static EngineProfile> {
    EngineKind::parse(id).map(profile)
}

pub fn is_message_line(engine: &str, v: &Value) -> bool {
    profile_of(engine).map_or(claude_message_line(v), |p| (p.message_line)(v))
}

pub fn profiles() -> &'static [EngineProfile] {
    &PROFILES
}

/// Codex and Antigravity start through `sh` and a FIFO, pi is a Unix launcher: a `claude_code_only` Nier offers Claude Code alone.
pub fn available(config: &Config, kind: EngineKind) -> bool {
    !config.claude_code_only || kind == EngineKind::DEFAULT
}

/// Why this Nier refuses `engine`, when it is one it knows and cannot run.
pub fn refusal(config: &Config, engine: &str) -> Option<String> {
    profile_of(engine).filter(|p| !available(config, p.kind)).map(|p| format!("{} is not available in Nier on Windows yet", p.label))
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
    fn flags_pin_old_name_checks() {
        let flags = |f: fn(&EngineProfile) -> bool| profiles().iter().map(f).collect::<Vec<_>>();
        assert_eq!(flags(|p| p.provider_prefixed_models), [false, true, false, false]);
        assert_eq!(flags(|p| p.free_model_ids), [true, false, false, false]);
        assert_eq!(flags(|p| p.projects_layout), [true, false, false, false]);
        assert_eq!(flags(|p| p.trust_dialog), [true, false, false, false]);
        assert_eq!(flags(|p| p.bare_uuids), [true, false, false, false]);
        assert_eq!(flags(|p| p.reads_context), [true, false, false, false]);
        assert_eq!(flags(|p| p.mirrors_history), [true, true, false, false]);
        assert_eq!(flags(|p| p.records_sessions), [true, true, true, false]);
        assert!(profile_of("nope").is_none());
    }

    #[test]
    fn message_lines_follow_each_format() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let claude = profile(EngineKind::ClaudeCode).message_line;
        assert!(claude(&v(r#"{"type":"user"}"#)) && claude(&v(r#"{"type":"assistant"}"#)));
        assert!(!claude(&v(r#"{"type":"user","isMeta":true}"#)) && !claude(&v(r#"{"type":"message"}"#)) && !claude(&v("{}")));
        let pi = profile(EngineKind::Pi).message_line;
        assert!(pi(&v(r#"{"type":"message"}"#)) && !pi(&v(r#"{"type":"user"}"#)));
    }

    #[test]
    fn parsers_exist_except_agy() {
        let has: Vec<bool> = profiles().iter().map(|p| p.parser.is_some()).collect();
        assert_eq!(has, [true, true, true, false]);
    }
}
