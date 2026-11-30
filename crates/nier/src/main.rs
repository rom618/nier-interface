use nier::{AppState, config::Config, db};
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let command = std::env::args().nth(1).unwrap_or_default();
    match command.as_str() {
        "serve" => serve().await,
        "import" => import().await,
        _ => {
            eprintln!("usage: nier serve");
            std::process::exit(2);
        }
    }
}

async fn serve() -> anyhow::Result<()> {
    let config = Arc::new(Config::from_env());
    let pool = db::connect(&config.db_path).await?;
    let state = AppState { pool, config: config.clone() };
    let imported = nier::services::topics::import_folders(&state).await?;
    tracing::info!(imported, "issue folders imported");
    let listener = tokio::net::TcpListener::bind(&config.http_addr).await?;
    tracing::info!(addr = %config.http_addr, "nier listening");
    axum::serve(listener, nier::router(state)).await?;
    Ok(())
}

async fn import() -> anyhow::Result<()> {
    let config = Arc::new(Config::from_env());
    let pool = db::connect(&config.db_path).await?;
    let state = AppState { pool, config };
    let imported = nier::services::topics::import_folders(&state).await?;
    println!("imported {imported} folders");
    Ok(())
}
