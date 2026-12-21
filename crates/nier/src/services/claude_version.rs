use crate::AppState;
use crate::config::Config;
use crate::db::items::{self as items_q, By, NewItem, Owner};
use crate::db::now_ms;
use crate::error::ServiceResult;
use crate::services::items;
use crate::services::topics;
use crate::services::update::{self, Cache, StatusView};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

pub const NOTIFIED_FILE: &str = "claude-notified";
pub const INSTALLED_CACHE_SECS: u64 = 3600;
const VERSION_LIMIT_SECS: u64 = 10;
const KEYS_JSON: &str = include_str!("../../tests/fixtures/forms/keys.json");

pub fn parse(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split_whitespace().next()?.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

pub fn token(text: &str) -> Option<String> {
    let t = text.split_whitespace().next()?;
    parse(t).map(|_| t.to_string())
}

pub fn tested() -> &'static str {
    static TESTED: OnceLock<String> = OnceLock::new();
    TESTED.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(KEYS_JSON).unwrap_or_default();
        v["claude_version"].as_str().and_then(token).unwrap_or_default()
    })
}

pub fn newer(installed: &str, tested: &str) -> bool {
    match (parse(installed), parse(tested)) {
        (Some(i), Some(t)) => i > t,
        _ => false,
    }
}

pub async fn installed(config: &Config) -> Option<String> {
    let run = tokio::process::Command::new(&config.claude_bin).arg("--version").kill_on_drop(true).output();
    match tokio::time::timeout(Duration::from_secs(VERSION_LIMIT_SECS), run).await {
        Ok(Ok(out)) if out.status.success() => {
            let found = token(&String::from_utf8_lossy(&out.stdout));
            if found.is_none() {
                tracing::warn!("claude --version printed no version");
            }
            found
        }
        Ok(Ok(out)) => {
            tracing::warn!(status = %out.status, "claude --version failed");
            None
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "claude --version could not run");
            None
        }
        Err(_) => {
            tracing::warn!("claude --version timed out");
            None
        }
    }
}

pub async fn installed_cached(config: &Config, cache: &Cache) -> Option<String> {
    {
        let g = cache.claude.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, v)) = g.as_ref() && at.elapsed() < Duration::from_secs(INSTALLED_CACHE_SECS) {
            return v.clone();
        }
    }
    let found = installed(config).await;
    *cache.claude.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), found.clone()));
    found
}

#[derive(Debug, PartialEq)]
pub struct Notified {
    pub version: String,
    pub item_id: Option<i64>,
}

pub fn read_notified(dir: &Path) -> Option<Notified> {
    let text = std::fs::read_to_string(dir.join(NOTIFIED_FILE)).ok()?;
    let mut parts = text.split_whitespace();
    let version = parts.next()?.to_string();
    let item_id = parts.next().and_then(|s| s.parse().ok());
    Some(Notified { version, item_id })
}

pub fn write_notified(dir: &Path, n: &Notified) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let line = match n.item_id {
        Some(id) => format!("{} {id}\n", n.version),
        None => format!("{}\n", n.version),
    };
    std::fs::write(dir.join(NOTIFIED_FILE), line)
}

pub fn item_text(installed: &str, tested: &str, build_tested: Option<&str>) -> String {
    let checked = match build_tested.and_then(token) {
        Some(v) => format!(" (checked with Claude Code {v})"),
        None => String::new(),
    };
    format!("Claude Code updated to {installed}; this Nier was checked with {tested}. A Nier update is ready{checked}: Settings > About > Update.")
}

async fn close_open(state: &AppState, id: i64, line: &str) -> ServiceResult<()> {
    let Some(row) = items_q::get(&state.pool, id).await? else {
        return Ok(());
    };
    if row.state == "closed" {
        return Ok(());
    }
    items_q::close(&state.pool, id, line, false, By::Nier, now_ms()).await?;
    if let Some(row) = items_q::get(&state.pool, id).await? {
        items::publish(state, row).await?;
    }
    Ok(())
}

async fn run(state: &AppState) -> ServiceResult<()> {
    let config = &state.config;
    let Some(url) = config.update_url.as_deref() else {
        return Ok(());
    };
    let Some(installed) = installed_cached(config, &state.update).await else {
        return Ok(());
    };
    let notified = read_notified(&config.update_dir);
    if !newer(&installed, tested()) {
        if let Some(n) = notified {
            if let Some(id) = n.item_id {
                close_open(state, id, "this Nier now matches Claude Code").await?;
            }
            let _ = std::fs::remove_file(config.update_dir.join(NOTIFIED_FILE));
        }
        return Ok(());
    }
    if notified.as_ref().is_some_and(|n| n.version == installed) {
        return Ok(());
    }
    let Some(latest) = update::latest(url, &state.update).await else {
        return Ok(());
    };
    if !update::is_newer(crate::BUILD_ID, crate::build_time(), &latest) {
        return Ok(());
    }
    if let Some(id) = notified.and_then(|n| n.item_id) {
        close_open(state, id, "replaced by a newer Claude Code notice").await?;
    }
    let text = item_text(&installed, tested(), latest.claude_version.as_deref());
    let topic = topics::general(state).await?;
    let n = NewItem { kind: "later".into(), short: items::short_of(&text), text, topic_id: Some(topic.id), owner: Owner::Person, ..Default::default() };
    let made = items::create(state, n).await?;
    if let Err(e) = write_notified(&config.update_dir, &Notified { version: installed, item_id: Some(made.id) }) {
        tracing::warn!(error = %e, "claude notice state was not saved");
    }
    Ok(())
}

pub async fn check(state: &AppState) {
    if let Err(e) = run(state).await {
        tracing::warn!(error = %e, "claude version check failed");
    }
}

pub async fn status(config: &Config, cache: &Cache) -> StatusView {
    let mut view = update::status(config, cache).await;
    view.checked_with = tested().to_string();
    if view.enabled {
        let installed = installed_cached(config, cache).await;
        view.claude_newer = installed.as_deref().is_some_and(|i| newer(i, tested()));
        view.claude_version = installed;
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_line_parses_to_its_numbers() {
        assert_eq!(parse("2.1.350 (Claude Code)"), Some((2, 1, 350)));
        assert_eq!(parse("2.1"), None);
        assert_eq!(parse("nope"), None);
        assert_eq!(token("2.1.350 (Claude Code)\n").as_deref(), Some("2.1.350"));
    }

    #[test]
    fn newer_compares_numbers_and_ignores_what_it_cannot_read() {
        assert!(!newer("2.1.350", "2.1.350"));
        assert!(!newer("2.1.9", "2.1.350"));
        assert!(newer("2.1.351", "2.1.350"));
        assert!(newer("2.2.0", "2.1.350"));
        assert!(newer("3.0.0", "2.9.999"));
        assert!(!newer("garbage", "2.1.350"));
        assert!(!newer("2.1.350", ""));
    }

    #[test]
    fn the_tested_version_comes_from_the_recorded_forms() {
        assert!(parse(tested()).is_some());
    }

    #[test]
    fn the_notified_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_notified(dir.path()), None);
        write_notified(dir.path(), &Notified { version: "2.2.0".into(), item_id: Some(7) }).unwrap();
        assert_eq!(read_notified(dir.path()), Some(Notified { version: "2.2.0".into(), item_id: Some(7) }));
        write_notified(dir.path(), &Notified { version: "2.2.1".into(), item_id: None }).unwrap();
        assert_eq!(read_notified(dir.path()), Some(Notified { version: "2.2.1".into(), item_id: None }));
    }

    #[test]
    fn the_item_text_names_both_versions_and_the_build_check_when_known() {
        let t = item_text("2.2.0", "2.1.350", Some("2.1.400 (Claude Code)"));
        assert!(t.contains("updated to 2.2.0"));
        assert!(t.contains("checked with 2.1.350"));
        assert!(t.contains("(checked with Claude Code 2.1.400)"));
        assert!(!item_text("2.2.0", "2.1.350", None).contains("(checked with Claude Code"));
    }
}
