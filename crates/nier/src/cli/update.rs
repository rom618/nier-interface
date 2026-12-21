use crate::config::Config;
use crate::services::update::{self, Options};

pub const USAGE: &str = "usage: nier update check | apply";

#[derive(Debug, PartialEq)]
pub enum Command {
    Check,
    Apply,
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    match args {
        [a] if a == "check" => Ok(Command::Check),
        [a] if a == "apply" => Ok(Command::Apply),
        _ => Err(USAGE.into()),
    }
}

pub async fn run(config: &Config, cmd: Command) -> i32 {
    let Some(opts) = Options::from_config(config) else {
        eprintln!("NIER_UPDATE_URL is not set: this machine does not update itself");
        return 1;
    };
    match cmd {
        Command::Check => match update::check(&opts.url, &opts.current_build, opts.current_time).await {
            Ok(c) => {
                println!("{}", serde_json::json!({"current": c.current, "latest": c.latest.build, "available": c.available}));
                0
            }
            Err(e) => {
                eprintln!("update check failed: {e}");
                1
            }
        },
        Command::Apply => match update::apply(&opts, &|line| println!("{line}")).await {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("update failed: {e}");
                1
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_check_and_apply_only() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse(&a(&["check"])), Ok(Command::Check));
        assert_eq!(parse(&a(&["apply"])), Ok(Command::Apply));
        assert!(parse(&a(&["apply", "x"])).is_err());
        assert!(parse(&a(&[])).is_err());
    }
}
