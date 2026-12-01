use crate::db::Pool;
use crate::services::agent_keys;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "usage: nier agent-key create <name> --scope read|write [--file PATH] [--force] | list | revoke <name>";

#[derive(Debug, PartialEq)]
pub enum Command {
    Create { name: String, scope: String, file: Option<PathBuf>, force: bool },
    List,
    Revoke { name: String },
}

pub fn default_key_file() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".config/nier/agent-key")
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("list") if args.len() == 1 => Ok(Command::List),
        Some("revoke") if args.len() == 2 => Ok(Command::Revoke { name: args[1].clone() }),
        Some("create") => {
            let name = args.get(1).filter(|a| !a.starts_with("--")).ok_or_else(|| USAGE.to_string())?.clone();
            let (mut scope, mut file, mut force) = (None, None, false);
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--scope" => {
                        scope = Some(args.get(i + 1).ok_or_else(|| USAGE.to_string())?.clone());
                        i += 2;
                    }
                    "--file" => {
                        file = Some(PathBuf::from(args.get(i + 1).ok_or_else(|| USAGE.to_string())?));
                        i += 2;
                    }
                    "--force" => {
                        force = true;
                        i += 1;
                    }
                    _ => return Err(USAGE.to_string()),
                }
            }
            Ok(Command::Create { name, scope: scope.ok_or_else(|| USAGE.to_string())?, file, force })
        }
        _ => Err(USAGE.to_string()),
    }
}

pub async fn create(pool: &Pool, name: &str, scope: &str, path: &Path, force: bool) -> anyhow::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if !force && std::fs::symlink_metadata(path).is_ok() {
        anyhow::bail!("{} exists; pass --force to overwrite it", path.display());
    }
    let token = agent_keys::create(pool, name, scope).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    let written = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).mode(0o600);
        if force {
            opts.create(true).truncate(true);
        } else {
            opts.create_new(true);
        }
        let mut file = opts.open(path)?;
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        file.write_all(token.as_bytes())
    })();
    if let Err(e) = written {
        let _ = agent_keys::revoke(pool, name).await;
        anyhow::bail!("key file {} not written: {e}", path.display());
    }
    Ok(path.to_path_buf())
}

pub async fn list_lines(pool: &Pool) -> anyhow::Result<Vec<String>> {
    let rows = agent_keys::list(pool).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(rows
        .into_iter()
        .map(|k| {
            let state = if k.revoked.is_some() { "revoked" } else { "live" };
            format!("{}\t{}\t{}\tcreated {}\tlast used {}", k.name, k.scope, state, k.created, k.last_used.map(|t| t.to_string()).unwrap_or_else(|| "never".into()))
        })
        .collect())
}

pub async fn run(pool: &Pool, cmd: Command) -> anyhow::Result<()> {
    match cmd {
        Command::Create { name, scope, file, force } => {
            let path = file.unwrap_or_else(default_key_file);
            let written = create(pool, &name, &scope, &path, force).await?;
            println!("{}", written.display());
        }
        Command::List => {
            for line in list_lines(pool).await? {
                println!("{line}");
            }
        }
        Command::Revoke { name } => {
            agent_keys::revoke(pool, &name).await.map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("revoked {name}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_the_subcommands() {
        assert_eq!(parse(&args(&["list"])).unwrap(), Command::List);
        assert_eq!(parse(&args(&["revoke", "x"])).unwrap(), Command::Revoke { name: "x".into() });
        assert_eq!(parse(&args(&["create", "k", "--scope", "write", "--file", "/tmp/f", "--force"])).unwrap(), Command::Create { name: "k".into(), scope: "write".into(), file: Some("/tmp/f".into()), force: true });
        assert_eq!(parse(&args(&["create", "k", "--scope", "read"])).unwrap(), Command::Create { name: "k".into(), scope: "read".into(), file: None, force: false });
    }

    #[test]
    fn rejects_bad_usage() {
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["create", "k"])).is_err());
        assert!(parse(&args(&["create", "--scope", "read"])).is_err());
        assert!(parse(&args(&["create", "k", "--scope"])).is_err());
        assert!(parse(&args(&["create", "k", "--scope", "read", "--bogus"])).is_err());
        assert!(parse(&args(&["revoke"])).is_err());
    }
}
