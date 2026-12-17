use crate::config::Config;
use crate::db::{self, bundle as q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_bundle::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ExportOpts {
    pub topics: Vec<i64>,
    pub out: PathBuf,
    pub force: bool,
    pub with_scratch: bool,
    pub home: PathBuf,
}

#[derive(Debug, Default)]
pub struct ExportReport {
    pub lines: Vec<String>,
    pub counts: BTreeMap<String, i64>,
}

async fn write_table(pool: &db::Pool, table: &str, topics: &[i64], dir: &Path) -> ServiceResult<i64> {
    let file = std::fs::File::create(dir.join(format!("{table}.jsonl"))).map_err(internal)?;
    let mut out = std::io::BufWriter::new(file);
    let mut sink = |line: String| -> std::io::Result<()> {
        out.write_all(line.as_bytes())?;
        out.write_all(b"\n")
    };
    let n = q::dump(pool, table, topics, &mut sink).await?;
    out.flush().map_err(internal)?;
    Ok(n)
}

async fn write_runs(pool: &db::Pool, ids: &[i64], dir: &Path) -> ServiceResult<i64> {
    let file = std::fs::File::create(dir.join("sort_runs.jsonl")).map_err(internal)?;
    let mut out = std::io::BufWriter::new(file);
    let mut sink = |line: String| -> std::io::Result<()> {
        out.write_all(line.as_bytes())?;
        out.write_all(b"\n")
    };
    let n = q::dump_ids(pool, "sort_runs", ids, &mut sink).await?;
    out.flush().map_err(internal)?;
    Ok(n)
}

fn transcript_ids_of(row: &crate::db::bundle::JsonRow) -> Option<Vec<i64>> {
    let text = get_str(row, "transcript_ids")?;
    serde_json::from_str::<Vec<i64>>(text).ok()
}

fn keep_proposals(dir: &Path, transcripts: &HashSet<i64>) -> ServiceResult<Vec<i64>> {
    let path = dir.join("sort_proposals.jsonl");
    let rows = read_rows(&path)?;
    let mut kept = Vec::new();
    let mut runs = Vec::new();
    for row in rows {
        let group = get_str(&row, "subject") == Some("session_group");
        if group {
            match transcript_ids_of(&row) {
                Some(ids) if !ids.is_empty() && ids.iter().all(|i| transcripts.contains(i)) => {}
                _ => continue,
            }
        }
        if let Some(run) = get_i64(&row, "run_id") {
            runs.push(run);
        }
        kept.push(Value::Object(row));
    }
    let mut out = std::io::BufWriter::new(std::fs::File::create(&path).map_err(internal)?);
    for row in &kept {
        writeln!(out, "{row}").map_err(internal)?;
    }
    out.flush().map_err(internal)?;
    runs.sort_unstable();
    runs.dedup();
    Ok(runs)
}

pub async fn run(cfg: &Config, opts: &ExportOpts) -> ServiceResult<ExportReport> {
    let mut topics = opts.topics.clone();
    topics.sort_unstable();
    topics.dedup();
    if topics.is_empty() {
        return Err(ServiceError::BadRequest("give at least one --topic <id>".into()));
    }
    if opts.out.exists() {
        return Err(ServiceError::Conflict(format!("{} exists; an export never overwrites a file", opts.out.display())));
    }
    if !cfg.db_path.exists() {
        return Err(ServiceError::Conflict(format!("{} does not exist", cfg.db_path.display())));
    }
    let out_abs = if opts.out.is_absolute() { opts.out.clone() } else { std::env::current_dir().map_err(internal)?.join(&opts.out) };
    let stage = TempDir(out_abs.with_file_name(format!("{}.staging-{}", out_abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), std::process::id())));
    let root = stage.0.join("bundle");
    let db_dir = root.join(DB_DIR);
    std::fs::create_dir_all(&db_dir).map_err(internal)?;
    let snapshot = stage.0.join("source.db");
    db::vacuum_into(&cfg.db_path, &snapshot).await?;
    let pool = q::open_read_only(&snapshot).await?;
    let result = export_from(cfg, opts, &topics, &pool, &root, &db_dir, &out_abs).await;
    pool.close().await;
    let mut report = result?;
    if opts.with_scratch {
        report.lines.extend(worktree_warnings(cfg, &topics));
    }
    Ok(report)
}

fn worktree_warnings(cfg: &Config, topics: &[i64]) -> Vec<String> {
    use crate::services::migrate::worktrees::{Kind, all_in};
    topics
        .iter()
        .filter_map(|id| {
            let linked = all_in(&cfg.scratch_dir.join(id.to_string()).join(crate::services::topic_files::WORK)).into_iter().filter(|(_, k)| *k == Kind::Worktree).count();
            (linked > 0).then(|| format!("WARN {linked} git worktree(s) in the scratch work/ of topic {id}: their commits stay here and their .git file still points to this machine's shared clone; push their branches, and after import recreate each one with git worktree add instead of using the copy"))
        })
        .collect()
}

async fn export_from(cfg: &Config, opts: &ExportOpts, topics: &[i64], pool: &db::Pool, root: &Path, db_dir: &Path, out: &Path) -> ServiceResult<ExportReport> {
    let present = q::topic_ids_present(pool, topics).await?;
    let missing: Vec<String> = topics.iter().filter(|t| !present.contains(t)).map(|t| t.to_string()).collect();
    if !missing.is_empty() {
        return Err(ServiceError::BadRequest(format!("no topic with id {}", missing.join(", "))));
    }
    let live = q::live_worker_threads(pool, topics).await?;
    if !live.is_empty() && !opts.force {
        return Err(ServiceError::Conflict(format!("a worker is running on thread(s) {}; stop it, or pass --force to export anyway (its newest messages may be missing)", live.iter().map(i64::to_string).collect::<Vec<_>>().join(", "))));
    }
    let schema_version = db::applied_migration(pool).await?;
    let mut report = ExportReport::default();
    if !live.is_empty() {
        report.lines.push(format!("WARN worker running on thread(s) {}; exported with --force", live.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")));
    }
    for table in q::EXPORT_TABLES {
        if table == "sort_runs" {
            continue;
        }
        let n = write_table(pool, table, topics, db_dir).await?;
        report.counts.insert(table.to_string(), n);
    }
    let transcripts = read_rows(&db_dir.join("transcripts.jsonl"))?;
    let transcript_set: HashSet<i64> = transcripts.iter().filter_map(|r| get_i64(r, "id")).collect();
    let runs = keep_proposals(db_dir, &transcript_set)?;
    let kept = read_rows(&db_dir.join("sort_proposals.jsonl"))?.len() as i64;
    report.counts.insert("sort_proposals".into(), kept);
    let n = write_runs(pool, &runs, db_dir).await?;
    report.counts.insert("sort_runs".into(), n);

    let mut manifest_topics = Vec::new();
    for row in read_rows(&db_dir.join("topics.jsonl"))? {
        manifest_topics.push(ManifestTopic { id: get_i64(&row, "id").unwrap_or(0), name: get_str(&row, "name").unwrap_or("").to_string(), created: get_i64(&row, "created").unwrap_or(0) });
    }

    let job = CopyJob { rewrite_cwd: None, dry_run: false };
    let mut created = Vec::new();
    let mut folders = CopyStats::default();
    for id in topics {
        let src = cfg.topics_dir.join(id.to_string());
        if src.is_dir() {
            folders.add(&copy_tree(&src, &root.join(TOPICS_DIR).join(id.to_string()), &job, &mut created).map_err(internal)?);
        } else {
            report.lines.push(format!("WARN topic folder {} is missing; nothing to copy for topic {id}", src.display()));
        }
        if opts.with_scratch {
            let src = cfg.scratch_dir.join(id.to_string());
            if src.is_dir() {
                folders.add(&copy_tree(&src, &root.join(SCRATCH_DIR).join(id.to_string()), &job, &mut created).map_err(internal)?);
            } else {
                report.lines.push(format!("WARN scratch folder {} is missing", src.display()));
            }
        }
    }
    if folders.links > 0 {
        report.lines.push(format!("WARN {} symbolic link(s) in the folders were not copied", folders.links));
    }
    report.lines.push(format!("FILES {} folder file(s), {} bytes", folders.files, folders.bytes));

    let projects = cfg.claude_projects_dir.to_string_lossy().into_owned();
    let map = PathMap {
        src_home: String::new(),
        dst_home: String::new(),
        src_topics: String::new(),
        dst_topics: String::new(),
        src_scratch: String::new(),
        dst_scratch: String::new(),
        src_projects: projects.clone(),
        dst_projects: projects,
        topics: Default::default(),
    };
    let mut files = CopyStats::default();
    for row in &transcripts {
        let engine = get_str(row, "engine").unwrap_or("");
        let path = get_str(row, "path").unwrap_or("");
        let id = get_i64(row, "id").unwrap_or(0);
        if !crate::engine::profile_of(engine).is_some_and(|p| p.projects_layout) {
            report.lines.push(format!("WARN transcript {id} ({engine}): its file is not bundled, only the row and its events"));
            continue;
        }
        let Some(rel) = map.projects_relative(path).filter(|r| safe_relative(r)) else {
            report.lines.push(format!("WARN transcript {id}: {path} is not under {}; file not bundled", cfg.claude_projects_dir.display()));
            continue;
        };
        let src = Path::new(path);
        if !src.is_file() {
            report.lines.push(format!("WARN transcript {id}: file {path} is missing; skipped"));
            continue;
        }
        let dst = root.join(PROJECTS_DIR).join(rel);
        copy_file(src, &dst, &job, &mut created, &mut files).map_err(internal)?;
        if get_str(row, "agent_id").unwrap_or("").is_empty() {
            let sibling = src.with_extension("");
            if sibling.is_dir() {
                files.add(&copy_tree(&sibling, &dst.with_extension(""), &job, &mut created).map_err(internal)?);
            }
        }
    }
    report.lines.push(format!("TRANSCRIPT FILES {} file(s), {} bytes", files.files, files.bytes));

    let manifest = Manifest {
        format: FORMAT,
        source_host: host_name(),
        source_home: opts.home.to_string_lossy().into_owned(),
        source_topics: cfg.topics_dir.to_string_lossy().into_owned(),
        source_scratch: cfg.scratch_dir.to_string_lossy().into_owned(),
        source_projects: cfg.claude_projects_dir.to_string_lossy().into_owned(),
        schema_version,
        build: crate::BUILD_ID.to_string(),
        exported_at: db::now_ms(),
        with_scratch: opts.with_scratch,
        topics: manifest_topics,
        tables: report.counts.clone(),
    };
    std::fs::write(root.join(MANIFEST), serde_json::to_string_pretty(&manifest).map_err(internal)?).map_err(internal)?;
    tar_create(out, root)?;
    for (table, n) in &report.counts {
        report.lines.push(format!("ROWS {table:.<24} {n}"));
    }
    report.lines.push(format!("WROTE {}", out.display()));
    Ok(report)
}
