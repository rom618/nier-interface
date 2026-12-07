use crate::AppState;
use crate::services::migrate::{self, Opts, preflight::ProcFs};
use std::path::PathBuf;

#[derive(Debug, PartialEq)]
pub enum Cmd {
    Run { dry_run: bool, only: Option<String> },
    Trust { dry_run: bool },
    Docs { dry_run: bool, repos: Vec<PathBuf> },
}

pub const USAGE: &str = "usage: nier migrate [--dry-run] [--only <topic>] | nier migrate trust [--dry-run] | nier migrate docs [--dry-run] <repo>...";

pub fn parse(args: &[String]) -> Result<Cmd, String> {
    let (sub, rest) = match args.first().map(String::as_str) {
        Some(s @ ("trust" | "docs")) => (Some(s), &args[1..]),
        _ => (None, args),
    };
    let mut dry_run = false;
    let mut only = None;
    let mut repos = Vec::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry-run" => dry_run = true,
            "--only" if sub.is_none() => only = Some(it.next().ok_or("--only needs a topic name")?.clone()),
            f if f.starts_with("--") => return Err(format!("unknown flag {f}")),
            path if sub == Some("docs") => repos.push(PathBuf::from(path)),
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    match sub {
        Some("trust") => Ok(Cmd::Trust { dry_run }),
        Some("docs") if repos.is_empty() => Err("docs needs at least one repo path".into()),
        Some("docs") => Ok(Cmd::Docs { dry_run, repos }),
        _ => Ok(Cmd::Run { dry_run, only }),
    }
}

pub async fn run(state: &AppState, cmd: Cmd) -> anyhow::Result<i32> {
    let report = match cmd {
        Cmd::Run { dry_run, only } => {
            let mut opts = Opts::new(dry_run);
            opts.only = only;
            migrate::run(state, &ProcFs, &opts).await?
        }
        Cmd::Trust { dry_run } => migrate::trust_only(state, &ProcFs, &Opts::new(dry_run))?,
        Cmd::Docs { dry_run, repos } => migrate::docs(state, &repos, &Opts::new(dry_run)).await?,
    };
    Ok(if report.ok { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_the_three_forms() {
        assert_eq!(parse(&a(&[])).unwrap(), Cmd::Run { dry_run: false, only: None });
        assert_eq!(parse(&a(&["--dry-run", "--only", "x"])).unwrap(), Cmd::Run { dry_run: true, only: Some("x".into()) });
        assert_eq!(parse(&a(&["trust", "--dry-run"])).unwrap(), Cmd::Trust { dry_run: true });
        assert_eq!(parse(&a(&["docs", "--dry-run", "/r1", "/r2"])).unwrap(), Cmd::Docs { dry_run: true, repos: vec!["/r1".into(), "/r2".into()] });
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(&a(&["docs"])).is_err());
        assert!(parse(&a(&["--only"])).is_err());
        assert!(parse(&a(&["--nope"])).is_err());
        assert!(parse(&a(&["stray"])).is_err());
        assert!(parse(&a(&["trust", "--only", "x"])).is_err());
    }
}
