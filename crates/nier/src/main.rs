use nier::engine::claude_code::tmux;
use nier::platform::dirs;
use nier::engine::multi::MultiEngine;
use nier::engine::agy::{AgyConfig, AgyEngine};
use nier::engine::codex::{CodexConfig, CodexEngine};
use nier::engine::pi::{PiConfig, PiEngine};
use nier::engine::claude_code::{AdapterConfig, ClaudeCodeEngine};
use nier::{AppState, config::Config, db};
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let command = std::env::args().nth(1).unwrap_or_default();
    let feed = init_tracing(&command);
    match command.as_str() {
        "serve" => serve(feed).await,
        "mcp" => mcp().await,
        "hook" => hook().await,
        "sort" => sort().await,
        "dev" => dev().await,
        "agent-key" => agent_key().await,
        "migrate" => migrate(feed).await,
        "open" | "topics" => open_cmd(&command).await,
        "mirror" => mirror_cmd().await,
        "update" => update_cmd().await,
        "export" => export_cmd().await,
        "import" => import_cmd().await,
        "laposte-relay" => laposte_relay().await,
        #[cfg(windows)]
        "term-host" | "script-run" | "service" | "setup" => nier::cli::win::main(&command).await,
        "--help" | "-h" | "help" => {
            println!("{USAGE}{USAGE_WINDOWS}");
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}{USAGE_WINDOWS}");
            std::process::exit(2);
        }
    }
}

fn init_tracing(command: &str) -> Option<nier::services::applog::Feed> {
    use tracing_subscriber::Layer;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let fmt = tracing_subscriber::fmt::layer().with_filter(tracing_subscriber::EnvFilter::from_default_env());
    let wants_logs = matches!(command, "serve" | "migrate") && !Config::from_env().mirror;
    if !wants_logs {
        tracing_subscriber::registry().with(fmt).init();
        return None;
    }
    let (layer, feed) = nier::services::applog::channel();
    tracing_subscriber::registry().with(fmt).with(layer.with_filter(nier::services::applog::filter())).init();
    Some(feed)
}

const USAGE: &str = "usage: nier serve | mcp | hook permission | agent-key | open | topics | migrate | mirror push | export | import | update check | update apply
  nier export --topic <id> [--topic <id>...] --out <bundle.tar> [--with-scratch] [--force]
      writes the topics, threads, events, items, transcripts, folders and Claude Code transcript files into one tar
  nier import <bundle.tar> [--dry-run]
      adds the bundle's topics with new ids to this machine's database; the service must be stopped";

const USAGE_WINDOWS: &str = if cfg!(windows) { "\n  nier setup install | uninstall [--purge] | status\n  nier service start nier | stop nier | restart nier | status" } else { "" };

fn home_dir() -> std::path::PathBuf {
    dirs::home_opt().unwrap_or_default()
}

async fn export_cmd() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let opts = match nier::cli::bundle::parse_export(&args, home_dir()) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{}", nier::cli::bundle::EXPORT_USAGE);
            std::process::exit(2);
        }
    };
    std::process::exit(nier::cli::bundle::run_export(&Config::from_env(), opts).await);
}

async fn import_cmd() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let opts = match nier::cli::bundle::parse_import(&args, home_dir()) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{}", nier::cli::bundle::IMPORT_USAGE);
            std::process::exit(2);
        }
    };
    std::process::exit(nier::cli::bundle::run_import(&Config::from_env(), opts).await);
}

async fn build_state(config: Arc<Config>, boot: &nier::services::boot_status::BootStatus) -> anyhow::Result<AppState> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let pool = db::connect_reporting(&config.db_path, &|s| boot.report(s)).await?;
    let worker_exe = nier::services::stable_exe::for_workers(&std::env::current_exe()?, &config.scratch_dir.parent().unwrap_or(std::path::Path::new(".")).join("bin"));
    let mut adapter = AdapterConfig::new(config.claude_bin.clone(), config.claude_projects_dir.clone(), config.workers_dir.clone(), worker_exe.clone(), config.socket_path.clone());
    let secrets = [config.client_token_path.clone(), nier::cli::agent_key::default_key_file(), config.gate_secret_file.clone()];
    adapter.deny_rules = nier::engine::claude_code::adapter::secret_deny_rules(&secrets, dirs::home_opt().as_deref());
    adapter.disabled_plugins = config.worker_disabled_plugins.clone();
    adapter.append_prompt_file = config.worker_append_prompt_file.clone();
    adapter.plugin_dirs = config.worker_plugin_dirs.clone();
    adapter.plugin_allow = nier::config::plugin_script_rules(&config.worker_plugin_dirs);
    adapter.nier_url = Some(format!("http://{}", config.http_addr));
    adapter.judge = config.permission_judge;
    let laposte_env = if config.laposte.is_some() { nier::services::laposte::worker_env() } else { Vec::new() };
    adapter.extra_env = laposte_env.clone();
    let claude = Arc::new(ClaudeCodeEngine::new(tmux::runner(), adapter));
    let home = dirs::home_opt().unwrap_or_default();
    let mut pi_cfg = PiConfig::new(
        std::env::var("NIER_PI_BIN").unwrap_or_else(|_| home.join(".pi/agent/bin/pi").to_string_lossy().into_owned()),
        config.pi_sessions_dir.clone(),
        worker_exe.clone(),
        config.socket_path.clone(),
    );
    pi_cfg.extra_env = laposte_env.clone();
    let pi = Arc::new(PiEngine::new(tmux::runner(), pi_cfg));
    let mut codex_cfg = CodexConfig::new(config.codex_bin.clone(), config.workers_dir.clone(), worker_exe.clone(), config.socket_path.clone());
    codex_cfg.extra_env = laposte_env.clone();
    let codex = Arc::new(CodexEngine::new(tmux::runner(), codex_cfg));
    let mut agy_cfg = AgyConfig::new(config.agy_bin.clone(), config.workers_dir.clone(), worker_exe, config.socket_path.clone());
    agy_cfg.extra_env = laposte_env;
    agy_cfg.hooks_file = config.agy_hooks.clone();
    agy_cfg.guard = config.agy_guard.clone();
    agy_cfg.context_command = config.agy_context_command.clone();
    agy_cfg.append_prompt_file = config.worker_append_prompt_file.clone();
    if let nier::config::UsageConfig::Aether { url, key_path } = &config.usage {
        agy_cfg.aether = Some((url.clone(), key_path.clone()));
    }
    let agy = Arc::new(AgyEngine::new(tmux::runner(), agy_cfg));
    let engine = Arc::new(MultiEngine::new(claude, pi, codex, agy));
    let mut state = AppState::new(pool, config.clone(), engine, nier::services::bugs::load_sink(&config.dsn_path));
    state.client_token = Arc::new(nier::services::auth::ensure_client_token(&config.client_token_path)?);
    Ok(state)
}

async fn serve_mirror() -> anyhow::Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = Arc::new(Config::from_env());
    let swap = db::Swap::default();
    let pool = db::connect_mirror(&config.db_path, &swap).await.map_err(|e| anyhow::anyhow!("{}: {e}", config.db_path.display()))?;
    let state = AppState::new(pool, config.clone(), Arc::new(nier::engine::fake::FakeEngine::new()), Arc::new(nier::services::bugs::LogSink));
    let listener = tokio::net::TcpListener::bind(&config.http_addr).await.map_err(|e| anyhow::anyhow!("{}: {e}", config.http_addr))?;
    nier::services::mirror_watch::spawn(state.clone(), swap);
    tracing::info!(addr = %config.http_addr, db = %config.db_path.display(), "nier mirror listening");
    if let Some(addr) = config.extra_http_addr.clone() {
        nier::http::extra_listener::spawn(addr, nier::extra_router(state.clone()));
    }
    let router = nier::router(state);
    axum::serve(listener, router.into_make_service_with_connect_info::<nier::services::peer::Peer>()).await?;
    Ok(())
}

async fn serve(feed: Option<nier::services::applog::Feed>) -> anyhow::Result<()> {
    let config = Arc::new(Config::from_env());
    if config.mirror {
        return serve_mirror().await;
    }
    let listener = tokio::net::TcpListener::bind(&config.http_addr).await.map_err(|e| anyhow::anyhow!("{}: {e} (is another nier serve running?)", config.http_addr))?;
    let boot = Arc::new(nier::services::boot_status::BootStatus::default());
    let started = boot.clone();
    nier::http::boot::serve(listener, config.extra_http_addr.clone(), boot, async move {
        let state = build_state(config, &started).await?;
        if let Some(feed) = feed {
            nier::services::applog::spawn_writer(state.pool.clone(), feed);
            nier::services::applog::spawn_shipper(state.clone());
        }
        started.startup();
        nier::services::delivery::fail_left_queued(&state).await?;
        nier::services::task_ingest::backfill(&state).await?;
        let cut_off = nier::services::auto_items_checks::cut_off(&state).await?;
        nier::services::workers::rebuild(&state).await?;
        nier::services::scripts::resume(&state).await?;
        let st = state.clone();
        tokio::spawn(async move { nier::services::migrate::trust::at_start(&st, &nier::services::migrate::preflight::ProcFs, std::time::Duration::from_secs(5)).await });
        nier::services::pending_kept::spawn_restart_expiry(state.clone());
        nier::services::topics::ensure_chat(&state).await?;
        nier::services::workers::spawn_sweeper(state.clone());
        nier::services::auto_items_checks::resume(&state, cut_off);
        nier::services::disk::spawn_disk_watch(state.clone());
        if nier::services::scratch_sweep::enabled() {
            nier::services::low_disk::spawn(state.clone());
        }
        nier::services::warming::spawn_warmer(state.clone());
        nier::services::item_alarm::spawn(state.clone());
        if state.config.sort_weekly {
            nier::services::sort::spawn_weekly(state.clone());
        }
        nier::services::subagents::spawn_watcher(state.clone());
        nier::services::transcripts::spawn_scanner(state.clone());
        nier::services::upkeep::spawn_daily(state.clone());
        nier::services::auth::spawn_reconciler(state.clone());
        nier::services::laposte::spawn(&state);
        let internal = state.clone();
        tokio::spawn(async move {
            if let Err(e) = nier::internal::serve(internal).await {
                tracing::error!(error = %e, "internal socket stopped");
            }
        });
        Ok(nier::http::boot::Ready { main: nier::router(state.clone()), extra: nier::extra_router(state) })
    })
    .await
}

async fn laposte_relay() -> anyhow::Result<()> {
    let Some(socket) = std::env::args().nth(2) else {
        eprintln!("usage: nier laposte-relay <socket> (started by nier serve, one per topic)");
        std::process::exit(2);
    };
    let done = nier::services::laposte::relay(std::path::Path::new(&socket)).await;
    // tokio's stdin read sits on a blocking thread the runtime waits for at shutdown: without exit, a relay whose daemon left lives until Nier closes its stdin.
    std::process::exit(if done.is_ok() { 0 } else { 1 })
}

async fn mcp() -> anyhow::Result<()> {
    let caller: Box<dyn nier::cli::uclient::InternalCaller> =
        match nier::cli::uclient::SocketCaller::from_env() {
            Ok(c) => Box::new(c),
            Err(e) => Box::new(nier::cli::uclient::MissingEnv(format!(
                "{e}: the nier tools only work inside a Nier conversation"
            ))),
        };
    let stdin = tokio::io::BufReader::new(tokio::io::stdin());
    nier::cli::mcp::serve(stdin, tokio::io::stdout(), caller.as_ref()).await?;
    Ok(())
}

async fn hook() -> anyhow::Result<()> {
    use tokio::io::AsyncReadExt;
    let which = std::env::args().nth(2);
    if !matches!(which.as_deref(), Some("permission" | "status")) {
        eprintln!("usage: nier hook permission | status");
        std::process::exit(2);
    }
    let mut input = String::new();
    tokio::io::stdin().read_to_string(&mut input).await?;
    let caller = nier::cli::uclient::SocketCaller::from_env();
    if which.as_deref() == Some("status") {
        let Ok(caller) = caller else { return Ok(()) };
        nier::cli::hook::run_status(&input, &caller).await;
        print!(" ");
        return Ok(());
    }
    let out = match caller {
        Ok(caller) => nier::cli::hook::run(&input, &caller).await,
        Err(_) => nier::cli::hook::deny(nier::cli::hook::UNREACHABLE),
    };
    println!("{out}");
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

async fn agent_key() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let cmd = match nier::cli::agent_key::parse(&args) {
        Ok(c) => c,
        Err(usage) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
    };
    let config = Config::from_env();
    let pool = db::connect(&config.db_path).await?;
    nier::cli::agent_key::run(&pool, cmd).await
}

async fn migrate(mut feed: Option<nier::services::applog::Feed>) -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let cmd = match nier::cli::migrate::parse(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n{}", nier::cli::migrate::USAGE);
            std::process::exit(2);
        }
    };
    let state = build_state(Arc::new(Config::from_env()), &nier::services::boot_status::BootStatus::default()).await?;
    let code = nier::cli::migrate::run(&state, cmd).await?;
    if let Some(feed) = feed.as_mut() {
        nier::services::applog::drain(&state.pool, feed).await;
    }
    std::process::exit(code);
}

async fn open_cmd(command: &str) -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let parsed = if command == "open" { nier::cli::open::parse_open(&args) } else { nier::cli::open::parse_topics(&args) };
    let cmd = match parsed {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n{}", nier::cli::open::USAGE);
            std::process::exit(2);
        }
    };
    std::process::exit(nier::cli::open::run(&Config::from_env(), cmd).await?);
}

async fn update_cmd() -> anyhow::Result<()> {
    #[cfg(windows)]
    nier::cli::win::load_settings()?;
    let _ = rustls::crypto::ring::default_provider().install_default();
    let args: Vec<String> = std::env::args().skip(2).collect();
    let cmd = match nier::cli::update::parse(&args) {
        Ok(c) => c,
        Err(usage) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
    };
    std::process::exit(nier::cli::update::run(&Config::from_env(), cmd).await);
}

async fn mirror_cmd() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let cmd = match nier::cli::mirror::parse(&args) {
        Ok(c) => c,
        Err(usage) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
    };
    std::process::exit(nier::cli::mirror::run(&Config::from_env(), cmd).await);
}
