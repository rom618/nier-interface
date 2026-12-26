use crate::config::Config;
use crate::db::{self, bundle as q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_bundle::*;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ImportOpts {
    pub bundle: PathBuf,
    pub dry_run: bool,
    pub home: PathBuf,
}

#[derive(Debug, Default)]
pub struct ImportReport {
    pub lines: Vec<String>,
    pub topics: Vec<(i64, i64, String)>,
    pub threads: Vec<(i64, i64)>,
    pub counts: BTreeMap<String, i64>,
}

#[derive(Default)]
struct Ids {
    threads: HashMap<i64, i64>,
    transcripts: HashMap<i64, i64>,
    events: HashMap<i64, i64>,
    workers: HashMap<i64, i64>,
    pending: HashMap<i64, i64>,
    runs: HashMap<i64, i64>,
}

struct TranscriptFile {
    rel: String,
    dst: PathBuf,
    main: bool,
}

fn mp(map: &HashMap<i64, i64>, value: Option<i64>) -> Option<i64> {
    value.and_then(|v| map.get(&v).copied())
}

fn bump(counts: &mut BTreeMap<String, i64>, table: &str) {
    *counts.entry(table.to_string()).or_insert(0) += 1;
}

fn db_file(root: &Path, table: &str) -> PathBuf {
    root.join(DB_DIR).join(format!("{table}.jsonl"))
}

pub async fn run(cfg: &Config, opts: &ImportOpts) -> ServiceResult<ImportReport> {
    if !opts.bundle.is_file() {
        return Err(ServiceError::BadRequest(format!("{} is not a file", opts.bundle.display())));
    }
    if crate::services::migrate::preflight::http_answers(&cfg.http_addr).await {
        return Err(ServiceError::Conflict(format!("something answers on {}; stop the service first, an import writes the database under it", cfg.http_addr)));
    }
    if !cfg.db_path.exists() {
        return Err(ServiceError::Conflict(format!("{} does not exist; start nier once on this machine first", cfg.db_path.display())));
    }
    let parent = cfg.db_path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let stage = TempDir(parent.join(format!(".import-{}", std::process::id())));
    tar_extract(&opts.bundle, &stage.0)?;
    let manifest = read_manifest(&stage.0)?;
    let pool = q::open_target(&cfg.db_path).await?;
    let result = import_into(cfg, opts, &pool, &stage.0, &manifest).await;
    pool.close().await;
    result
}

async fn import_into(cfg: &Config, opts: &ImportOpts, pool: &db::Pool, root: &Path, manifest: &Manifest) -> ServiceResult<ImportReport> {
    let target = db::applied_migration(pool).await?;
    if target != manifest.schema_version {
        return Err(ServiceError::Conflict(format!("schema mismatch: the bundle is at migration {}, this database is at {target}; export and import with the same Nier version", manifest.schema_version)));
    }
    if target != db::known_migration() {
        return Err(ServiceError::Conflict(format!("this database is at migration {target} but this build knows {}; start nier once to apply the pending migrations", db::known_migration())));
    }
    for t in &manifest.topics {
        if let Some(id) = q::topic_imported_before(pool, &t.name, t.created).await? {
            return Err(ServiceError::Conflict(format!("topic {} (created {}) is already here as topic {id}; this bundle was imported before, nothing was changed", t.name, t.created)));
        }
    }
    for row in read_rows(&db_file(root, "transcripts"))? {
        let (engine, session, agent) = (get_str(&row, "engine").unwrap_or(""), get_str(&row, "session_id").unwrap_or(""), get_str(&row, "agent_id").unwrap_or(""));
        if q::transcript_exists(pool, engine, session, agent).await? {
            return Err(ServiceError::Conflict(format!("transcript {engine} {session} {agent} is already in this database; nothing was changed")));
        }
    }
    let mut uuids = Vec::new();
    for row in rows_iter(&db_file(root, "events"))? {
        if let Some(u) = get_str(&row?, "source_uuid") {
            uuids.push(u.to_string());
        }
    }
    for uuid in uuids {
        if q::event_uuid_exists(pool, &uuid).await? {
            return Err(ServiceError::Conflict(format!("an event with source uuid {uuid} is already in this database; nothing was changed")));
        }
    }

    let mut map = PathMap {
        src_home: manifest.source_home.clone(),
        dst_home: opts.home.to_string_lossy().into_owned(),
        src_topics: manifest.source_topics.clone(),
        dst_topics: cfg.topics_dir.to_string_lossy().into_owned(),
        src_scratch: manifest.source_scratch.clone(),
        dst_scratch: cfg.scratch_dir.to_string_lossy().into_owned(),
        src_projects: manifest.source_projects.clone(),
        dst_projects: cfg.claude_projects_dir.to_string_lossy().into_owned(),
        topics: HashMap::new(),
    };
    let mut report = ImportReport::default();
    let mut tx = db::begin_write(pool).await?;
    let files = match import_rows(&mut tx, root, &mut map, &mut report).await {
        Ok(f) => f,
        Err(e) => {
            let _ = tx.rollback().await;
            return Err(e);
        }
    };
    let mut created = Vec::new();
    let mut fresh_dirs = Vec::new();
    let copied = copy_files(cfg, opts, root, manifest, &map, &files, &mut created, &mut fresh_dirs, &mut report);
    match copied {
        Ok(()) if !opts.dry_run => {
            if let Err(e) = tx.commit().await {
                cleanup(&created, &fresh_dirs);
                return Err(e.into());
            }
        }
        Ok(()) => {
            let _ = tx.rollback().await;
        }
        Err(e) => {
            let _ = tx.rollback().await;
            cleanup(&created, &fresh_dirs);
            return Err(e);
        }
    }
    for (table, n) in &report.counts.clone() {
        report.lines.push(format!("ROWS {table:.<24} {n}"));
    }
    report.lines.push(if opts.dry_run { "DRY RUN nothing was written".into() } else { "DONE".into() });
    Ok(report)
}

fn cleanup(created: &[PathBuf], fresh_dirs: &[PathBuf]) {
    for f in created.iter().rev() {
        let _ = std::fs::remove_file(f);
    }
    for d in fresh_dirs {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[allow(clippy::too_many_arguments)]
fn copy_files(cfg: &Config, opts: &ImportOpts, root: &Path, manifest: &Manifest, map: &PathMap, files: &[TranscriptFile], created: &mut Vec<PathBuf>, fresh: &mut Vec<PathBuf>, report: &mut ImportReport) -> ServiceResult<()> {
    let plain = CopyJob { rewrite_cwd: None, dry_run: opts.dry_run };
    let mut folders = CopyStats::default();
    let mut dirs = vec![(TOPICS_DIR, &cfg.topics_dir)];
    if manifest.with_scratch {
        dirs.push((SCRATCH_DIR, &cfg.scratch_dir));
    }
    for (kind, base) in dirs {
        for (old, new) in &map.topics {
            let dst = base.join(new.to_string());
            if !dst.exists() {
                fresh.push(dst.clone());
            }
            let src = root.join(kind).join(old.to_string());
            if src.is_dir() {
                folders.add(&copy_tree(&src, &dst, &plain, created).map_err(internal)?);
            }
            if !opts.dry_run && kind == TOPICS_DIR {
                for sub in crate::services::topic_files::TOPIC_LAYOUT {
                    std::fs::create_dir_all(dst.join(sub)).map_err(internal)?;
                }
            }
        }
    }
    if folders.existed > 0 {
        report.lines.push(format!("WARN {} folder file(s) already existed and were kept", folders.existed));
    }
    report.lines.push(format!("{} {} folder file(s), {} bytes", if opts.dry_run { "WOULD COPY" } else { "COPIED" }, folders.files, folders.bytes));
    let job = CopyJob { rewrite_cwd: Some(map), dry_run: opts.dry_run };
    let mut transcripts = CopyStats::default();
    for f in files {
        let src = root.join(PROJECTS_DIR).join(&f.rel);
        if src.is_file() {
            copy_file(&src, &f.dst, &job, created, &mut transcripts).map_err(internal)?;
        } else if f.main {
            report.lines.push(format!("WARN transcript file {} is not in the bundle", f.rel));
        }
        let sibling = src.with_extension("");
        if f.main && sibling.is_dir() {
            transcripts.add(&copy_tree(&sibling, &f.dst.with_extension(""), &job, created).map_err(internal)?);
        }
    }
    if transcripts.existed > 0 {
        report.lines.push(format!("WARN {} transcript file(s) already existed and were kept", transcripts.existed));
    }
    report.lines.push(format!("{} {} transcript file(s), {} bytes", if opts.dry_run { "WOULD COPY" } else { "COPIED" }, transcripts.files, transcripts.bytes));
    Ok(())
}

async fn new_topic_name(tx: &mut q::Tx, name: &str) -> ServiceResult<String> {
    if !q::topic_name_taken(tx, name).await? {
        return Ok(name.to_string());
    }
    let mut n = 1;
    loop {
        let candidate = if n == 1 { format!("{name}-imported") } else { format!("{name}-imported-{n}") };
        if !q::topic_name_taken(tx, &candidate).await? {
            return Ok(candidate);
        }
        n += 1;
    }
}

async fn import_items(tx: &mut q::Tx, root: &Path, map: &PathMap, ids: &Ids, report: &mut ImportReport) -> ServiceResult<()> {
    let mut items: HashMap<i64, i64> = HashMap::new();
    let mut during: Vec<(i64, i64)> = Vec::new();
    let links_file = db_file(root, "item_links");
    let mut links: Vec<(i64, i64)> = Vec::new();
    if links_file.is_file() {
        links = read_rows(&links_file)?.iter().filter_map(|r| get_i64(r, "item_id").zip(get_i64(r, "after_id"))).collect();
    }
    for mut row in read_rows(&db_file(root, "items"))? {
        let old = get_i64(&row, "id").unwrap_or(0);
        row.remove("id");
        if let Some(after) = get_i64(&row, "after_item")
            && !links_file.is_file()
        {
            links.push((old, after));
        }
        if let Some(task) = get_i64(&row, "during_item") {
            during.push((old, task));
        }
        for col in ["after_item", "during_item"] {
            if row.contains_key(col) {
                set_opt(&mut row, col, None);
            }
        }
        set_opt(&mut row, "woken_at", None);
        remap(&mut row, "topic_id", &map.topics);
        remap(&mut row, "thread_id", &ids.threads);
        remap(&mut row, "target_topic_id", &map.topics);
        remap(&mut row, "event_id", &ids.events);
        let old_pending = get_i64(&row, "pending_id");
        let new_pending = mp(&ids.pending, old_pending);
        set_opt(&mut row, "pending_id", new_pending);
        if old_pending.is_some() && new_pending.is_none() && matches!(get_str(&row, "state"), Some("open" | "selected")) {
            row.insert("state".into(), Value::String("dismissed".into()));
            row.insert("closed_line".into(), Value::String("not carried over: its prompt was still open on the source".into()));
            row.insert("closed_by".into(), Value::String("nier".into()));
        }
        row.insert("laposte_mid".into(), Value::Null);
        for col in ["log_path", "source_file"] {
            if let Some(p) = get_str(&row, col).map(str::to_string) {
                row.insert(col.into(), Value::String(map.rewrite(&p)));
            }
        }
        if let (Some(file), Some(text), Some("open" | "selected")) = (get_str(&row, "source_file").map(str::to_string), get_str(&row, "source_text").map(str::to_string), get_str(&row, "state")) {
            if q::open_item_source_taken(tx, &file, &text).await? {
                for col in ["source_file", "source_line", "source_text"] {
                    row.insert(col.into(), Value::Null);
                }
                report.lines.push(format!("WARN item \"{}\" is also open on this machine from the same todo line; its todo link was dropped", get_str(&row, "short").unwrap_or("")));
            }
        }
        let new = q::insert_row(tx, "items", &row).await?;
        items.insert(old, new);
        bump(&mut report.counts, "items");
    }
    for (old, after) in links {
        if let (Some(&new), Some(&target)) = (items.get(&old), items.get(&after)) {
            q::insert_link(tx, new, target).await?;
        }
    }
    for (old, task) in during {
        if let (Some(&new), Some(&target)) = (items.get(&old), items.get(&task)) {
            q::set_column(tx, "items", "during_item", new, Some(target)).await?;
        }
    }
    Ok(())
}

async fn import_rows(tx: &mut q::Tx, root: &Path, map: &mut PathMap, report: &mut ImportReport) -> ServiceResult<Vec<TranscriptFile>> {
    let mut ids = Ids::default();
    let mut moved: Vec<(i64, i64)> = Vec::new();
    let mut parents: Vec<(i64, i64)> = Vec::new();
    let mut t_parents: Vec<(i64, i64)> = Vec::new();
    let mut files = Vec::new();

    for mut row in read_rows(&db_file(root, "topics"))? {
        let old = get_i64(&row, "id").unwrap_or(0);
        row.remove("id");
        let name = get_str(&row, "name").unwrap_or("").to_string();
        let new_name = new_topic_name(tx, &name).await?;
        if new_name != name {
            report.lines.push(format!("RENAMED topic {name} -> {new_name} (the name was taken)"));
        }
        row.insert("name".into(), Value::String(new_name.clone()));
        let old_folder = get_str(&row, "folder").unwrap_or("").to_string();
        if let Some(m) = get_i64(&row, "moved_to_thread") {
            moved.push((old, m));
        }
        row.insert("moved_to_thread".into(), Value::Null);
        let new = q::insert_row(tx, "topics", &row).await?;
        map.topics.insert(old, new);
        q::set_text(tx, "topics", "folder", new, &map.rewrite(&old_folder)).await?;
        report.topics.push((old, new, new_name));
        bump(&mut report.counts, "topics");
    }

    for mut row in read_rows(&db_file(root, "threads"))? {
        let old = get_i64(&row, "id").unwrap_or(0);
        row.remove("id");
        remap(&mut row, "topic_id", &map.topics);
        let parent = get_i64(&row, "parent_thread_id");
        set_opt(&mut row, "parent_thread_id", None);
        let new = q::insert_row(tx, "threads", &row).await?;
        ids.threads.insert(old, new);
        if let Some(p) = parent {
            parents.push((new, p));
        }
        report.threads.push((old, new));
        bump(&mut report.counts, "threads");
    }

    for mut row in read_rows(&db_file(root, "transcripts"))? {
        let old = get_i64(&row, "id").unwrap_or(0);
        row.remove("id");
        let (path, cwd) = (get_str(&row, "path").unwrap_or("").to_string(), get_str(&row, "start_cwd").map(str::to_string));
        let engine = get_str(&row, "engine").unwrap_or("").to_string();
        let agent_empty = get_str(&row, "agent_id").unwrap_or("").is_empty();
        let new_path = if path.is_empty() { path.clone() } else { map.transcript_path(&path, cwd.as_deref()) };
        row.insert("path".into(), Value::String(new_path.clone()));
        if let Some(c) = &cwd {
            row.insert("start_cwd".into(), Value::String(map.rewrite(c)));
        }
        remap(&mut row, "topic_id", &map.topics);
        remap(&mut row, "thread_id", &ids.threads);
        if let Some(p) = get_i64(&row, "parent_id") {
            t_parents.push((old, p));
        }
        set_opt(&mut row, "parent_id", None);
        let new = q::insert_row(tx, "transcripts", &row).await?;
        ids.transcripts.insert(old, new);
        bump(&mut report.counts, "transcripts");
        if crate::engine::profile_of(&engine).is_some_and(|p| p.projects_layout) {
            if let Some(rel) = map.projects_relative(&path).filter(|r| safe_relative(r)) {
                files.push(TranscriptFile { rel: rel.to_string(), dst: PathBuf::from(&new_path), main: agent_empty });
            }
        }
    }
    for (old, p) in t_parents {
        let (Some(&new), parent) = (ids.transcripts.get(&old), ids.transcripts.get(&p).copied()) else { continue };
        q::set_column(tx, "transcripts", "parent_id", new, parent).await?;
    }

    for row in rows_iter(&db_file(root, "events"))? {
        let mut row = row?;
        let old = get_i64(&row, "id").unwrap_or(0);
        row.remove("id");
        let thread = mp(&ids.threads, get_i64(&row, "thread_id")).ok_or_else(|| ServiceError::BadRequest(format!("event {old} belongs to a thread that is not in the bundle")))?;
        set_opt(&mut row, "thread_id", Some(thread));
        remap(&mut row, "transcript_id", &ids.transcripts);
        let new = q::insert_row(tx, "events", &row).await?;
        ids.events.insert(old, new);
        bump(&mut report.counts, "events");
    }

    for row in rows_iter(&db_file(root, "events_fts"))? {
        let row = row?;
        let (Some(rowid), Some(thread), Some(topic)) = (mp(&ids.events, get_i64(&row, "rowid")), mp(&ids.threads, get_i64(&row, "thread_id")), mp(&map.topics, get_i64(&row, "topic_id"))) else { continue };
        q::insert_fts(tx, rowid, get_str(&row, "text").unwrap_or(""), thread, topic).await?;
        bump(&mut report.counts, "events_fts");
    }

    for mut row in read_rows(&db_file(root, "workers"))? {
        let old = get_i64(&row, "id").unwrap_or(0);
        row.remove("id");
        let Some(thread) = mp(&ids.threads, get_i64(&row, "thread_id")) else { continue };
        set_opt(&mut row, "thread_id", Some(thread));
        row.insert("state".into(), Value::String("dead".into()));
        row.insert("token_hash".into(), Value::String("imported".into()));
        let engine = get_str(&row, "engine").unwrap_or(crate::engine::EngineKind::DEFAULT.id()).to_string();
        let new = q::insert_row(tx, "workers", &row).await?;
        q::set_text(tx, "workers", "tmux_name", new, &crate::engine::multi::worker_name(&engine, new)).await?;
        ids.workers.insert(old, new);
        bump(&mut report.counts, "workers");
    }

    for mut row in read_rows(&db_file(root, "pending"))? {
        let old = get_i64(&row, "id").unwrap_or(0);
        row.remove("id");
        let Some(thread) = mp(&ids.threads, get_i64(&row, "thread_id")) else { continue };
        set_opt(&mut row, "thread_id", Some(thread));
        remap(&mut row, "worker_id", &ids.workers);
        let new = q::insert_row(tx, "pending", &row).await?;
        ids.pending.insert(old, new);
        bump(&mut report.counts, "pending");
    }

    import_items(tx, root, map, &ids, report).await?;

    for mut row in read_rows(&db_file(root, "topic_folders"))? {
        row.remove("id");
        let Some(topic) = mp(&map.topics, get_i64(&row, "topic_id")) else { continue };
        set_opt(&mut row, "topic_id", Some(topic));
        let path = map.rewrite(get_str(&row, "path").unwrap_or(""));
        if q::folder_path_taken(tx, &path).await? {
            report.lines.push(format!("WARN folder path {path} is already registered here; its row was skipped"));
            continue;
        }
        row.insert("path".into(), Value::String(path));
        q::insert_row(tx, "topic_folders", &row).await?;
        bump(&mut report.counts, "topic_folders");
    }

    for table in ["perm_rules", "topic_auto_items_off"] {
        for mut row in read_rows(&db_file(root, table))? {
            row.remove("id");
            let Some(topic) = mp(&map.topics, get_i64(&row, "topic_id")) else { continue };
            set_opt(&mut row, "topic_id", Some(topic));
            q::insert_row(tx, table, &row).await?;
            bump(&mut report.counts, table);
        }
    }

    for mut row in read_rows(&db_file(root, "sort_runs"))? {
        let old = get_i64(&row, "id").unwrap_or(0);
        row.remove("id");
        remap(&mut row, "topic_id", &map.topics);
        let new = q::insert_row(tx, "sort_runs", &row).await?;
        ids.runs.insert(old, new);
        bump(&mut report.counts, "sort_runs");
    }
    for mut row in read_rows(&db_file(root, "sort_proposals"))? {
        row.remove("id");
        let Some(run) = mp(&ids.runs, get_i64(&row, "run_id")) else { continue };
        let topic = mp(&map.topics, get_i64(&row, "topic_id"));
        if get_str(&row, "subject") == Some("topic") && topic.is_none() {
            continue;
        }
        if let Some(text) = get_str(&row, "transcript_ids").map(str::to_string) {
            let Ok(old_ids) = serde_json::from_str::<Vec<i64>>(&text) else { continue };
            let new_ids: Vec<i64> = old_ids.iter().filter_map(|i| ids.transcripts.get(i).copied()).collect();
            if new_ids.len() != old_ids.len() {
                continue;
            }
            row.insert("transcript_ids".into(), Value::String(serde_json::to_string(&new_ids).map_err(internal)?));
        }
        set_opt(&mut row, "run_id", Some(run));
        set_opt(&mut row, "topic_id", topic);
        q::insert_row(tx, "sort_proposals", &row).await?;
        bump(&mut report.counts, "sort_proposals");
    }

    for (new, old_parent) in parents {
        q::set_column(tx, "threads", "parent_thread_id", new, ids.threads.get(&old_parent).copied()).await?;
    }
    for (old_topic, old_thread) in moved {
        if let (Some(&t), Some(&th)) = (map.topics.get(&old_topic), ids.threads.get(&old_thread)) {
            q::set_column(tx, "topics", "moved_to_thread", t, Some(th)).await?;
        }
    }
    Ok(files)
}
