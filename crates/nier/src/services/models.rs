use crate::AppState;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use utoipa::ToSchema;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

const CLAUDE_MAIN: &[(&str, &str)] = &[("opus", "Opus 5.5"), ("sonnet", "Sonnet 5.5"), ("haiku", "Haiku 5.5"), ("fable", "Fable 5.2")];
const CLAUDE_OLDER: &[(&str, &str)] = &[("claude-opus-5", "Opus 5"), ("claude-opus-4-8", "Opus 4.8"), ("claude-sonnet-5", "Sonnet 5"), ("claude-sonnet-4-6", "Sonnet 4.6"), ("claude-haiku-4-5", "Haiku 4.5"), ("claude-fable-5-1", "Fable 5.1")];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
    pub group: String,
    pub provider: Option<String>,
}

pub type Cache = tokio::sync::Mutex<HashMap<String, Result<Vec<ModelChoice>, String>>>;

pub fn claude_models() -> Vec<ModelChoice> {
    let choice = |group: &str, (id, label): &(&str, &str)| ModelChoice { id: id.to_string(), label: label.to_string(), group: group.into(), provider: None };
    CLAUDE_MAIN.iter().map(|m| choice("main", m)).chain(CLAUDE_OLDER.iter().map(|m| choice("older", m))).collect()
}

pub fn agy_models() -> Vec<ModelChoice> {
    vec![ModelChoice { id: "gemini-4-hydrogen".into(), label: "Gemini 4 Hydrogen".into(), group: "main".into(), provider: None }]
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
    let child = tokio::process::Command::new(program).args(args).args(["--tool", engine, "--json"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(COMMAND_TIMEOUT, child).await.map_err(|_| format!("`{program}` took over {} s to list the {engine} models", COMMAND_TIMEOUT.as_secs()))?.map_err(|e| format!("`{program}` did not start: {e}"))?;
    if !out.status.success() {
        return Err(format!("`{program}` failed listing the {engine} models ({})", out.status));
    }
    parse(engine, &String::from_utf8_lossy(&out.stdout))
}

pub async fn list(state: &AppState, engine: &str, refresh: bool) -> Result<Vec<ModelChoice>, String> {
    use crate::engine::EngineKind;
    match EngineKind::parse(engine) {
        Some(EngineKind::ClaudeCode) => return Ok(claude_models()),
        Some(EngineKind::Agy) => return Ok(agy_models()),
        Some(EngineKind::Pi | EngineKind::Codex) | None => {}
    }
    let mut cache = state.models.lock().await;
    if refresh {
        cache.remove(engine);
    }
    if let Some(known) = cache.get(engine) {
        return known.clone();
    }
    let fresh = run(&state.config.models_command, engine).await;
    cache.insert(engine.to_string(), fresh.clone());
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

    #[test]
    fn agy_has_the_one_model_and_no_command_call() {
        let list = agy_models();
        assert_eq!(list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["gemini-4-hydrogen"]);
    }

    #[test]
    fn claude_models_are_the_fixed_list() {
        let list = claude_models();
        assert_eq!((list[0].id.as_str(), list[0].group.as_str(), list.len()), ("opus", "main", 10));
        assert!(list.iter().filter(|m| m.group == "older").all(|m| m.id.starts_with("claude-")));
    }
}
