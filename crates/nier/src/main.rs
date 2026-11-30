use nier::engine::claude_code::tmux::RealTmux;
use nier::engine::multi::MultiEngine;
use nier::engine::pi::{PiConfig, PiEngine};
use nier::engine::claude_code::{AdapterConfig, ClaudeCodeEngine};
use nier::{AppState, config::Config, db};
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let command = std::env::args().nth(1).unwrap_or_default();
    match command.as_str() {
        "serve" => serve().await,
        "import" => import().await,
        "mcp" => mcp().await,
        "hook" => hook().await,
        "sort" => sort().await,
        "dev" => dev().await,
        _ => {
            eprintln!("usage: nier serve | import | mcp | hook permission");
            std::process::exit(2);
        }
    }
}

async fn build_state() -> anyhow::Result<AppState> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = Arc::new(Config::from_env());
    let pool = db::connect(&config.db_path).await?;
    let adapter = AdapterConfig::new(config.claude_bin.clone(), config.claude_projects_dir.clone(), std::env::current_exe()?, config.socket_path.clone());
    let claude = Arc::new(ClaudeCodeEngine::new(Arc::new(RealTmux), adapter));
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let mut pi_cfg = PiConfig::new(
        std::env::var("NIER_PI_BIN").unwrap_or_else(|_| home.join(".pi/agent/bin/pi").to_string_lossy().into_owned()),
        std::env::var_os("NIER_PI_SESSIONS").map(std::path::PathBuf::from).unwrap_or_else(|| home.join(".pi/agent/sessions")),
        std::env::current_exe()?,
        config.socket_path.clone(),
    );
    pi_cfg.model = std::env::var("NIER_PI_MODEL").ok();
    let pi = Arc::new(PiEngine::new(Arc::new(RealTmux), pi_cfg));
    let engine = Arc::new(MultiEngine::new(claude, pi));
    let mut state = AppState::new(pool, config.clone(), engine, nier::services::bugs::load_sink(&config.dsn_path));
    state.client_token = Arc::new(nier::services::auth::ensure_client_token(&config.client_token_path)?);
    Ok(state)
}

async fn serve() -> anyhow::Result<()> {
    let state = build_state().await?;
    let imported = nier::services::topics::import_folders(&state).await?;
    tracing::info!(imported, "issue folders imported");
    nier::services::workers::rebuild(&state).await?;
    nier::services::workers::spawn_sweeper(state.clone());
    nier::services::warming::spawn_warmer(state.clone());
    if state.config.sort_weekly {
        nier::services::sort::spawn_weekly(state.clone());
    }
    nier::services::subagents::spawn_watcher(state.clone());
    let todo_state = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = nier::services::todo::sync(&todo_state).await {
                tracing::warn!(error = %e, "todo sync failed");
            }
            tokio::time::sleep(std::time::Duration::from_secs(300)).await;
        }
    });
    nier::services::auth::spawn_reconciler(state.clone());
    let listener = tokio::net::TcpListener::bind(&state.config.http_addr).await?;
    tracing::info!(addr = %state.config.http_addr, "nier listening");
    let internal = state.clone();
    tokio::spawn(async move {
        if let Err(e) = nier::internal::serve(internal).await {
            tracing::error!(error = %e, "internal socket stopped");
        }
    });
    axum::serve(listener, nier::router(state)).await?;
    Ok(())
}

async fn import() -> anyhow::Result<()> {
    let state = build_state().await?;
    let imported = nier::services::topics::import_folders(&state).await?;
    println!("imported {imported} folders");
    Ok(())
}

async fn mcp() -> anyhow::Result<()> {
    let caller = nier::cli::uclient::SocketCaller::from_env()?;
    let stdin = tokio::io::BufReader::new(tokio::io::stdin());
    nier::cli::mcp::serve(stdin, tokio::io::stdout(), &caller).await?;
    Ok(())
}

async fn hook() -> anyhow::Result<()> {
    use tokio::io::AsyncReadExt;
    if std::env::args().nth(2).as_deref() != Some("permission") {
        eprintln!("usage: nier hook permission");
        std::process::exit(2);
    }
    let mut input = String::new();
    tokio::io::stdin().read_to_string(&mut input).await?;
    let Ok(caller) = nier::cli::uclient::SocketCaller::from_env() else { return Ok(()) };
    if let Some(out) = nier::cli::hook::run(&input, &caller).await {
        println!("{out}");
    }
    Ok(())
}

async fn sort() -> anyhow::Result<()> {
    if std::env::args().nth(2).as_deref() != Some("propose") {
        eprintln!("usage: nier sort propose");
        std::process::exit(2);
    }
    let config = Config::from_env();
    let token = std::fs::read_to_string(&config.client_token_path)?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let res = reqwest::Client::new().post(format!("http://{}/api/sort/propose", config.http_addr)).header("x-nier-client", token.trim()).send().await?;
    let status = res.status();
    println!("{status} {}", res.text().await?);
    if !status.is_success() {
        std::process::exit(1);
    }
    Ok(())
}

async fn dev() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (Some("root-test"), Some(topic)) = (args.get(2).map(String::as_str), args.get(3)) else {
        eprintln!("usage: nier dev root-test <topic>");
        std::process::exit(2);
    };
    let config = Config::from_env();
    let token = std::fs::read_to_string(&config.client_token_path)?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let res = reqwest::Client::new().post(format!("http://{}/api/dev/root-test", config.http_addr)).header("x-nier-client", token.trim()).json(&serde_json::json!({"topic": topic})).send().await?;
    let status = res.status();
    println!("{status} {}", res.text().await?);
    if !status.is_success() {
        std::process::exit(1);
    }
    Ok(())
}
