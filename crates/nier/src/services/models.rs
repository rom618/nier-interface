use crate::AppState;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use utoipa::ToSchema;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const AGY_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const ERROR_TTL: Duration = Duration::from_secs(300);

const CLAUDE_MAIN: &[(&str, &str)] = &[("opus", "Opus 5.6"), ("sonnet", "Sonnet 5.6"), ("haiku", "Haiku 5.5"), ("fable", "Fable 5.2")];
const CLAUDE_OLDER: &[(&str, &str)] = &[("claude-opus-5-5", "Opus 5.5"), ("claude-opus-5", "Opus 5"), ("claude-opus-4-8", "Opus 4.8"), ("claude-sonnet-5-5", "Sonnet 5.5"), ("claude-sonnet-5", "Sonnet 5"), ("claude-sonnet-4-6", "Sonnet 4.6"), ("claude-haiku-4-5", "Haiku 4.5"), ("claude-fable-5-1", "Fable 5.1")];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
    pub group: String,
    pub provider: Option<String>,
}

pub type Slot = Arc<tokio::sync::Mutex<Option<(Instant, Result<Vec<ModelChoice>, String>)>>>;

pub type Cache = tokio::sync::Mutex<HashMap<String, Slot>>;

pub fn claude_models() -> Vec<ModelChoice> {
    let choice = |group: &str, (id, label): &(&str, &str)| ModelChoice { id: id.to_string(), label: label.to_string(), group: group.into(), provider: None };
    CLAUDE_MAIN.iter().map(|m| choice("main", m)).chain(CLAUDE_OLDER.iter().map(|m| choice("older", m))).collect()
}

/// Reads `agy models`: one `id<TAB>label` line per model, other lines ignored; the effort suffix is dropped and ids deduplicated.
pub fn parse_agy(out: &str) -> Result<Vec<ModelChoice>, String> {
    let mut list: Vec<ModelChoice> = Vec::new();
    for (id, label) in out.lines().filter_map(|line| line.split_once('\t')) {
        let id = id.trim();
        let label = label.trim().strip_suffix(&format!(" ({id})")).unwrap_or(label.trim());
        let base = crate::engine::profile::agy_base_model(id);
        let label = if base == id { label } else { label.rsplit_once(" (").map_or(label, |(head, _)| head) };
        if !list.iter().any(|m| m.id == base) {
            list.push(ModelChoice { id: base.to_string(), label: label.to_string(), group: "main".into(), provider: None });
        }
    }
    if list.is_empty() {
        return Err("agy listed no models".into());
    }
    Ok(list)
}

pub fn parse(engine: &str, out: &str) -> Result<Vec<ModelChoice>, String> {
    let value: Value = serde_json::from_str(out).map_err(|e| format!("the models list is not JSON: {e}"))?;
    let tool = value.as_array().and_then(|tools| tools.iter().find(|t| t["tool"] == engine)).ok_or_else(|| format!("the models list has no tool {engine}"))?;
    let models = tool["models"].as_array().ok_or_else(|| format!("the models list of {engine} has no models"))?;
    models
        .iter()
        .map(|m| {
            let model = m["model"].as_str().ok_or("a model has no id")?;
            let label = m["label"].as_str().unwrap_or(model);
            let provider = m["provider"].as_str().map(String::from);
            let prefixed = crate::engine::profile_of(engine).is_some_and(|p| p.provider_prefixed_models);
            let id = match (prefixed, &provider) {
                (true, Some(p)) => format!("{p}/{model}"),
                _ => model.to_string(),
            };
            let group = if label != model { "main" } else { "older" };
            Ok(ModelChoice { id, label: label.to_string(), group: group.into(), provider })
        })
        .collect::<Result<_, &str>>()
        .map_err(String::from)
}

async fn run(command: &[String], engine: &str) -> Result<Vec<ModelChoice>, String> {
    let (program, args) = command.split_first().ok_or("the models command is empty")?;
    let agy = crate::engine::EngineKind::parse(engine) == Some(crate::engine::EngineKind::Agy);
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args);
    if agy {
        cmd.arg("models");
    } else {
        cmd.args(["--tool", engine, "--json"]);
    }
    let limit = if agy { AGY_COMMAND_TIMEOUT } else { COMMAND_TIMEOUT };
    let child = cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(limit, child).await.map_err(|_| format!("`{program}` took over {} s to list the {engine} models", limit.as_secs()))?.map_err(|e| format!("`{program}` did not start: {e}"))?;
    if !out.status.success() {
        return Err(format!("`{program}` failed listing the {engine} models ({})", out.status));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    if agy { parse_agy(&stdout) } else { parse(engine, &stdout) }
}

pub async fn list(state: &AppState, engine: &str, refresh: bool) -> Result<Vec<ModelChoice>, String> {
    use crate::engine::EngineKind;
    let kind = EngineKind::parse(engine);
    match kind {
        Some(EngineKind::ClaudeCode) => return Ok(claude_models()),
        Some(EngineKind::Pi | EngineKind::Codex | EngineKind::Agy) | None => {}
    }
    let slot = state.models.lock().await.entry(engine.to_string()).or_default().clone();
    let mut entry = slot.lock().await;
    if refresh {
        *entry = None;
    }
    if let Some((at, known)) = entry.as_ref() {
        if known.is_ok() || at.elapsed() < ERROR_TTL {
            return known.clone();
        }
    }
    let command = if kind == Some(EngineKind::Agy) { vec![state.config.agy_bin.clone()] } else { state.config.models_command.clone() };
    let fresh = run(&command, engine).await;
    *entry = Some((Instant::now(), fresh.clone()));
    fresh
}

#[cfg(test)]
mod tests {
    use super::*;

    const PI: &str = r#"[{"tool":"pi","models":[{"model":"sol","label":"GPT Sol (gpt-6.2-sol)","provider":"ccflare-codex","window":null},{"model":"gpt-6.2-sol","label":"gpt-6.2-sol","provider":"ccflare-codex","window":null},{"model":"qwen","label":"Qwen (openai/qwen3.8-27b)","provider":"ccflare-openai","window":null}]}]"#;

    #[test]
    fn pi_ids_carry_their_provider_and_aliases_are_the_main_group() {
        let list = parse("pi", PI).unwrap();
        let view: Vec<(&str, &str, &str)> = list.iter().map(|m| (m.id.as_str(), m.group.as_str(), m.provider.as_deref().unwrap())).collect();
        assert_eq!(view, [("ccflare-codex/sol", "main", "ccflare-codex"), ("ccflare-codex/gpt-6.2-sol", "older", "ccflare-codex"), ("ccflare-openai/qwen", "main", "ccflare-openai")]);
    }

    #[test]
    fn only_the_pi_profile_prefixes_ids_and_unknown_engines_stay_bare() {
        for engine in ["codex", "unknown", "agy", "claude-code"] {
            let list = parse(engine, &PI.replace("\"pi\"", &format!("\"{engine}\""))).unwrap();
            assert_eq!(list[0].id, "sol", "{engine}");
        }
    }

    #[test]
    fn codex_ids_are_the_bare_model() {
        let list = parse("codex", &PI.replace("\"pi\"", "\"codex\"")).unwrap();
        assert_eq!(list[0].id, "sol");
    }

    #[test]
    fn a_list_without_the_tool_or_not_json_is_an_error() {
        assert!(parse("codex", PI).unwrap_err().contains("no tool codex"));
        assert!(parse("pi", "oops").unwrap_err().contains("not JSON"));
    }

    const AGY: &str = "Fetching available models...\n\
gemini-4-neon-high\tGemini 4 Neon (High)\n\
gemini-4-neon-low\tGemini 4 Neon (Low)\n\
gemini-4-neon-medium\tGemini 4 Neon (Medium)\n\
gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)\n\
gemini-4-carbon-low\tGemini 4 Carbon (Low)\n\
gemini-4-carbon-medium\tGemini 4 Carbon (Medium)\n\
gemini-4-carbon-high\tGemini 4 Carbon (High)\n\
gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\n\
gemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)\n\
gemini-4-hydrogen-high\tGemini 4 Hydrogen (High) (gemini-4-hydrogen-high)\n\
gemini-4-hydrogen-xhigh\tGemini 4 Hydrogen (XHigh) (gemini-4-hydrogen-xhigh)\n\
gemini-pro-orchestrator-neon\tOrchestrator (Neon)\n\
gemini-pro-orchestrator\tOrchestrator (Carbon)\n\
gemini-pro-orchestrator-argon\tOrchestrator (Argon)\n\
claude-opus-5-5-low\tClaude Opus 5.5 (Low)\n\
claude-opus-5-5-medium\tClaude Opus 5.5 (Medium)\n\
claude-opus-5-5-high\tClaude Opus 5.5 (High)\n\
claude-sonnet-5-5-low\tClaude Sonnet 5.5 (Low)\n\
claude-sonnet-5-5-medium\tClaude Sonnet 5.5 (Medium)\n\
claude-sonnet-5-5-high\tClaude Sonnet 5.5 (High)\n\
gemini-3.5-flash-lite\tGemini 3.5 Flash Lite (gemini-3.5-flash-lite)\n\
gemini-3.8-flash-tiered\tgemini-3.8-flash-tiered\n\
";

    #[test]
    fn agy_lines_are_id_tab_label_and_a_repeated_id_is_dropped_from_the_label() {
        let list = parse_agy(AGY).unwrap();
        let view: Vec<(&str, &str)> = list.iter().map(|m| (m.id.as_str(), m.label.as_str())).collect();
        assert_eq!(view, [
            ("gemini-4-neon", "Gemini 4 Neon"), ("gemini-4-carbon", "Gemini 4 Carbon"), ("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
            ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"), ("gemini-pro-orchestrator", "Orchestrator (Carbon)"), ("gemini-pro-orchestrator-argon", "Orchestrator (Argon)"),
            ("claude-opus-5-5", "Claude Opus 5.5"), ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
            ("gemini-3.5-flash-lite", "Gemini 3.5 Flash Lite"), ("gemini-3.8-flash-tiered", "gemini-3.8-flash-tiered")]);
        assert!(list.iter().all(|m| m.group == "main" && m.provider.is_none()));
        assert!(parse_agy("Fetching available models...\n").unwrap_err().contains("no models"));
    }

    #[test]
    fn a_stored_agy_id_with_an_effort_suffix_is_reduced_to_its_base() {
        let base = crate::engine::profile::agy_base_model;
        assert_eq!((base("gemini-4-hydrogen-high"), base("gemini-4-neon"), base("gemini-pro-orchestrator-neon"), base("claude-sonnet-5-5-xhigh")), ("gemini-4-hydrogen", "gemini-4-neon", "gemini-pro-orchestrator-neon", "claude-sonnet-5-5"));
    }

    #[test]
    fn claude_models_are_the_fixed_list() {
        let list = claude_models();
        assert_eq!((list[0].id.as_str(), list[0].group.as_str(), list.len()), ("opus", "main", 12));
        assert!(list.iter().filter(|m| m.group == "older").all(|m| m.id.starts_with("claude-")));
    }
}
