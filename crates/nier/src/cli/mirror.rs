use crate::config::Config;
use crate::services::mirror::{self, Outcome, RealRunner};

pub const USAGE: &str = "usage: nier mirror push [--force]";

#[derive(Debug, PartialEq)]
pub enum Command {
    Push { force: bool },
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("push") if args.len() == 1 => Ok(Command::Push { force: false }),
        Some("push") if args.len() == 2 && args[1] == "--force" => Ok(Command::Push { force: true }),
        _ => Err(USAGE.into()),
    }
}

pub async fn run(config: &Config, cmd: Command) -> i32 {
    let Command::Push { force } = cmd;
    match mirror::push(config, &RealRunner, force).await {
        Ok(Outcome::NoTarget) => {
            println!("mirror push: {} is absent, nothing to do", config.mirror_config_path.display());
            0
        }
        Ok(Outcome::Unreachable) => {
            println!("mirror push: the mirror host does not answer, skipped");
            0
        }
        Ok(Outcome::Pushed { db, topics }) => {
            println!("mirror push: database {}, topics {}", if db { "sent" } else { "unchanged" }, if topics { "synced" } else { "folder missing" });
            0
        }
        Err(e) => {
            eprintln!("mirror push failed: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_push_and_force_only() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse(&a(&["push"])), Ok(Command::Push { force: false }));
        assert_eq!(parse(&a(&["push", "--force"])), Ok(Command::Push { force: true }));
        assert!(parse(&a(&["push", "--x"])).is_err());
        assert!(parse(&a(&[])).is_err());
    }
}
