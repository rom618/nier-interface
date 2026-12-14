use crate::config::Config;
use crate::services::topic_export::{self, ExportOpts};
use crate::services::topic_import::{self, ImportOpts};
use std::path::PathBuf;

pub const EXPORT_USAGE: &str = "usage: nier export --topic <id> [--topic <id>...] --out <bundle.tar> [--with-scratch] [--force]";
pub const IMPORT_USAGE: &str = "usage: nier import <bundle.tar> [--dry-run]";

pub fn parse_export(args: &[String], home: PathBuf) -> Result<ExportOpts, String> {
    let mut topics = Vec::new();
    let mut out = None;
    let mut force = false;
    let mut with_scratch = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--topic" => {
                let v = it.next().ok_or("--topic needs an id")?;
                topics.push(v.parse::<i64>().map_err(|_| format!("`{v}` is not a topic id"))?);
            }
            "--out" => out = Some(PathBuf::from(it.next().ok_or("--out needs a path")?)),
            "--force" => force = true,
            "--with-scratch" => with_scratch = true,
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    if topics.is_empty() {
        return Err("give at least one --topic <id>".into());
    }
    let out = out.ok_or("--out <bundle.tar> is required")?;
    Ok(ExportOpts { topics, out, force, with_scratch, home })
}

pub fn parse_import(args: &[String], home: PathBuf) -> Result<ImportOpts, String> {
    let mut bundle = None;
    let mut dry_run = false;
    for a in args {
        match a.as_str() {
            "--dry-run" => dry_run = true,
            f if f.starts_with("--") => return Err(format!("unknown flag {f}")),
            path if bundle.is_none() => bundle = Some(PathBuf::from(path)),
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    Ok(ImportOpts { bundle: bundle.ok_or("the bundle path is required")?, dry_run, home })
}

pub async fn run_export(config: &Config, opts: ExportOpts) -> i32 {
    match topic_export::run(config, &opts).await {
        Ok(report) => {
            for line in report.lines {
                println!("{line}");
            }
            0
        }
        Err(e) => {
            eprintln!("export failed: {e}");
            1
        }
    }
}

pub async fn run_import(config: &Config, opts: ImportOpts) -> i32 {
    match topic_import::run(config, &opts).await {
        Ok(report) => {
            for line in &report.lines {
                println!("{line}");
            }
            println!("TOPICS old -> new");
            for (old, new, name) in &report.topics {
                println!("  {old} -> {new}  {name}");
            }
            println!("THREADS old -> new");
            for (old, new) in &report.threads {
                println!("  {old} -> {new}");
            }
            0
        }
        Err(e) => {
            eprintln!("import failed: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn export_takes_repeated_topics_and_requires_out() {
        let o = parse_export(&a(&["--topic", "3", "--topic", "9", "--out", "/x.tar", "--force", "--with-scratch"]), "/h".into()).unwrap();
        assert_eq!((o.topics, o.out, o.force, o.with_scratch), (vec![3, 9], PathBuf::from("/x.tar"), true, true));
        assert!(parse_export(&a(&["--topic", "3"]), "/h".into()).is_err());
        assert!(parse_export(&a(&["--out", "/x.tar"]), "/h".into()).is_err());
        assert!(parse_export(&a(&["--topic", "alpha", "--out", "/x.tar"]), "/h".into()).is_err());
        assert!(parse_export(&a(&["--topic", "3", "--out", "/x", "--nope"]), "/h".into()).is_err());
    }

    #[test]
    fn import_takes_one_path_and_dry_run() {
        let o = parse_import(&a(&["b.tar", "--dry-run"]), "/h".into()).unwrap();
        assert_eq!((o.bundle, o.dry_run), (PathBuf::from("b.tar"), true));
        assert!(parse_import(&a(&[]), "/h".into()).is_err());
        assert!(parse_import(&a(&["a", "b"]), "/h".into()).is_err());
        assert!(parse_import(&a(&["a", "--x"]), "/h".into()).is_err());
    }
}
