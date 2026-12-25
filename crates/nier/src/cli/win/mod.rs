pub mod script_run;
pub mod service;
pub mod setup;
pub mod supervisor;
pub mod term_host;

use crate::platform::dirs;

pub async fn main(command: &str) -> anyhow::Result<()> {
    match command {
        "term-host" => term_host::run().await,
        "script-run" => script_run::run().await,
        "service" => service::run().await,
        "setup" => setup::run().await,
        other => anyhow::bail!("unknown command {other}"),
    }
}

/// Gives a command typed in a terminal what the server reads in `nier.env`; a variable already set wins.
pub fn load_settings() -> anyhow::Result<()> {
    let home = dirs::home_opt().ok_or_else(|| anyhow::anyhow!("USERPROFILE is not set"))?;
    let text = match std::fs::read_to_string(supervisor::env::file(&home)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(anyhow::anyhow!("cannot read nier.env: {e}")),
    };
    for (name, value) in supervisor::env::parse(&text).0 {
        if std::env::var_os(&name).is_none() {
            // SAFETY: Windows guards its environment; no thread of this command reads it meanwhile.
            unsafe { std::env::set_var(name, value) };
        }
    }
    Ok(())
}
