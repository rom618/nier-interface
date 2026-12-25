pub mod script_run;
pub mod service;
pub mod setup;
pub mod supervisor;
pub mod term_host;

pub async fn main(command: &str) -> anyhow::Result<()> {
    match command {
        "term-host" => term_host::run().await,
        "script-run" => script_run::run().await,
        "service" => service::run().await,
        "setup" => setup::run().await,
        other => anyhow::bail!("unknown command {other}"),
    }
}
