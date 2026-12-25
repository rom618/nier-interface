//! `nier setup status`: what is installed and what Nier finds on this machine. No value of `nier.env` is printed.

use super::{Places, probe, registry};
use crate::cli::win::service::{self as supervisor, Verb};
use crate::cli::win::supervisor::env;
use crate::platform::term;
use crate::platform::term_wire::{Console, Request};
use crate::services::folder_trust;

fn yes(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

fn installed(places: &Places) {
    match std::fs::read_to_string(places.current().join("BUILD")) {
        Ok(build) if places.nier().is_file() => println!("installed: release {} in {}", build.trim(), places.short(&places.lib())),
        _ => println!("installed: no release in {}", places.short(&places.lib())),
    }
}

async fn server(places: &Places) -> anyhow::Result<()> {
    match supervisor::send(&places.home, Verb::Status).await? {
        Some(reply) => match reply.pid {
            Some(pid) => println!("server: {} (pid {pid})", reply.state),
            None => println!("server: {}", reply.state),
        },
        None => println!("server: stopped, the supervisor is not running"),
    }
    match probe::health(&places.address()).await {
        Some(body) => println!("health: ok, build {}", body["build"].as_str().unwrap_or("unknown")),
        None => println!("health: no answer from http://{}/api/health", places.address()),
    }
    Ok(())
}

async fn host() -> anyhow::Result<()> {
    match tokio::task::spawn_blocking(|| term::client::call(&Request::Info)).await? {
        Ok(info) if info.ok => {
            let console = match info.console {
                Some(Console::Bundled) => "bundled",
                Some(Console::System) => "system",
                None => "unknown",
            };
            println!("terminal host: running, {console} console, {} session(s)", info.sessions.unwrap_or(0));
        }
        _ => println!("terminal host: not running"),
    }
    Ok(())
}

async fn programs(places: &Places) {
    match probe::claude(&places.env, &places.home) {
        Some(claude) => {
            let version = probe::output(&claude, &["--version"], None).await;
            println!("claude: {} ({})", places.short(&claude), version.as_deref().unwrap_or("version unknown"));
            println!("mcp nier: {}", probe::mcp_command(&claude).await.map_or_else(|| "not registered".into(), |c| format!("registered ({c})")));
        }
        None => println!("claude: not found"),
    }
    match probe::git_bash(&places.env) {
        Some(bash) => println!("git bash: {}", bash.display()),
        None => println!("git bash: not found, Claude Code uses PowerShell"),
    }
    println!("python 3: {}", probe::python(&places.env).await.unwrap_or_else(|| "not found, only the bundled nier skill needs it".into()));
    match probe::webview_version(&places.registry) {
        Some(version) => println!("webview2: {version}"),
        None => println!("webview2: missing, get it from {}", probe::WEBVIEW_LINK),
    }
}

fn settings(places: &Places) -> anyhow::Result<()> {
    match std::fs::read_to_string(places.settings_file()) {
        Ok(text) => {
            let names: Vec<String> = env::parse(&text).0.into_iter().map(|(name, _)| name).collect();
            println!("nier.env: {}", names.join(" "));
        }
        Err(_) => println!("nier.env: missing"),
    }
    for folder in places.trusted_folders() {
        let trusted = folder_trust::missing(&places.claude_json(), &[&folder])?.is_empty();
        println!("trust {}: {}", places.short(&folder), yes(trusted));
    }
    let registry = &places.registry;
    let list = registry.text(registry::ENVIRONMENT_KEY, registry::PATH_VALUE)?.unwrap_or_default();
    println!("PATH has {}: {}", places.short(&places.bin()), yes(list.split(';').any(|e| places.names(e, &places.bin()))));
    println!("starts at login: {}", yes(registry.text(registry::RUN_KEY, registry::NAME)?.is_some_and(|v| places.runs_ours(&v))));
    println!("in Settings > Apps: {}", yes(registry.text(registry::UNINSTALL_KEY, "DisplayName")?.is_some() && places.entry_is_ours()?));
    println!("Start menu shortcut: {}", yes(places.shortcut().exists() && places.shortcut_is_ours()));
    Ok(())
}

pub async fn run(places: &Places) -> anyhow::Result<()> {
    installed(places);
    server(places).await?;
    host().await?;
    programs(places).await;
    settings(places)
}
