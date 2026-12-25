pub mod docs;
pub mod entries;
pub mod preflight;
pub mod trust;
pub(crate) mod worktrees;

use crate::AppState;
use crate::db::{migrate as mq, now_ms, topics as q};
use crate::error::{ServiceError, ServiceResult};
use crate::services::topic_files;
use crate::services::topics::TopicKind;
use entries::{Rewriter, Target};
use preflight::ProcessLister;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub async fn import_folders(state: &AppState) -> ServiceResult<usize> {
    let mut imported = 0;
    for (name, path) in unimported(state).await? {
        let folder = path.to_string_lossy().to_string();
        let now = now_ms();
        let topic = q::insert_topic(&state.pool, &name, TopicKind::Task.as_str(), &folder, state.config.permission_judge.new_topic_mode(), crate::engine::EngineKind::DEFAULT.id(), now).await?;
        q::insert_thread(&state.pool, topic.id, None, &name, 0, crate::engine::EngineKind::DEFAULT.id(), now).await?;
        imported += 1;
    }
    Ok(imported)
}

pub fn legacy_dir(cfg: &crate::config::Config) -> ServiceResult<&Path> {
    cfg.legacy_issues_dir.as_deref().ok_or_else(|| ServiceError::BadRequest("NIER_LEGACY_ISSUES is not set: set it to the folder that holds the old issue folders".into()))
}

async fn unimported(state: &AppState) -> ServiceResult<Vec<(String, PathBuf)>> {
    let dir = legacy_dir(&state.config)?;
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(Vec::new()) };
    let mut names: Vec<(String, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(|n| (n.to_string(), e.path())))
        .collect();
    names.sort();
    let mut out = Vec::new();
    for (name, path) in names {
        let folder = path.to_string_lossy().to_string();
        if q::topic_exists_by_folder(&state.pool, &folder).await? || q::get_topic_by_name(&state.pool, &name).await?.is_some() {
            continue;
        }
        out.push((name, path));
    }
    Ok(out)
}

pub struct Opts {
    pub dry_run: bool,
    pub only: Option<String>,
    pub home: PathBuf,
    pub host: String,
    pub other_hosts: Vec<String>,
    pub verify_wait: Duration,
    pub echo: bool,
}

impl Opts {
    pub fn new(dry_run: bool) -> Self {
        Self {
            dry_run,
            only: None,
            home: crate::platform::dirs::home_opt().unwrap_or_default(),
            host: crate::platform::dirs::machine_name().unwrap_or_default(),
            other_hosts: std::env::var("NIER_DOCS_OTHER_HOSTS").map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default(),
            verify_wait: Duration::from_secs(5),
            echo: true,
        }
    }
}

pub struct Log {
    pub lines: Vec<String>,
    echo: bool,
}

impl Log {
    pub fn new(echo: bool) -> Self {
        Self { lines: Vec::new(), echo }
    }

    pub fn push(&mut self, line: impl Into<String>) {
        let line = line.into();
        if self.echo {
            println!("{line}");
        }
        self.lines.push(line);
    }
}

pub struct Report {
    pub lines: Vec<String>,
    pub ok: bool,
}

fn short(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

fn tilde_prefix(legacy: &Path, home: &Path) -> Option<String> {
    legacy.strip_prefix(home).ok().filter(|_| !home.as_os_str().is_empty()).map(|r| format!("~/{}", r.display()))
}

fn mtime_ms(path: &Path) -> i64 {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn dir_is_empty(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut r| r.next().is_none())
}

fn child_names(path: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(path).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

#[derive(Debug)]
struct Step {
    from: String,
    to: String,
    scratch: bool,
    is_dir: bool,
    merge: bool,
    note_readme: bool,
    large: Vec<(String, u64)>,
}

impl Step {
    fn dest(&self, areas: &topic_files::Areas) -> PathBuf {
        if self.scratch { areas.scratch.join(&self.to) } else { areas.folder.join(&self.to) }
    }

    fn to_label(&self) -> String {
        if self.scratch { format!("{} (scratch)", self.to) } else { self.to.clone() }
    }
}

fn find_large(dir: &Path, base: &Path, min: u64, out: &mut Vec<(String, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.filter_map(|e| e.ok()) {
        let Ok(meta) = e.path().symlink_metadata() else { continue };
        if meta.is_dir() {
            find_large(&e.path(), base, min, out);
        } else if meta.is_file() && meta.len() >= min {
            out.push((e.path().strip_prefix(base).unwrap_or(&e.path()).to_string_lossy().into_owned(), meta.len()));
        }
    }
}

#[derive(Debug)]
struct TopicPlan {
    steps: Vec<Step>,
    clashes: Vec<String>,
}

fn plan_topic(old: &Path, areas: &topic_files::Areas, sort: bool, large_bytes: u64, handoff_thread: &str) -> TopicPlan {
    let mut steps = Vec::new();
    let mut clashes = Vec::new();
    for name in child_names(old) {
        let src = old.join(&name);
        let is_dir = is_real_dir(&src);
        let mapped = entries::map_rel(&name, sort, Some(mtime_ms(&src)));
        let (mut to, mut scratch) = (mapped.rel, mapped.scratch);
        if !sort && name == entries::HANDOFF {
            to = format!("{}/{handoff_thread}/{}", topic_files::HANDOFFS, entries::handoff_name(mtime_ms(&src)));
        }
        let mut merge = false;
        if !sort && entries::is_merge_dir(&name) {
            if is_dir {
                merge = true;
            } else {
                to = format!("work/{name}");
                scratch = true;
            }
        }
        let note_readme = !sort && name == entries::README && src.is_file();
        let mut step = Step { from: name.clone(), to, scratch, is_dir, merge, note_readme, large: Vec::new() };
        if merge && name == topic_files::OUT {
            find_large(&src, &src, large_bytes, &mut step.large);
            step.large.sort();
        }
        let dest = step.dest(areas);
        if merge {
            if exists(&dest) {
                if !is_real_dir(&dest) {
                    clashes.push(format!("{name}: target is not a directory"));
                } else if !dir_is_empty(&dest) {
                    let have = child_names(&dest);
                    if child_names(&src).iter().any(|c| have.contains(c)) {
                        clashes.push(format!("{name}/: an entry with the same name exists in the target"));
                    }
                }
            }
        } else if exists(&dest) {
            clashes.push(format!("{name}: {} exists in the target", step.to));
        }
        for (rel, _) in &step.large {
            if exists(&areas.scratch.join(topic_files::OUT).join(rel)) {
                clashes.push(format!("{name}/: a large file has a namesake in the scratch out/"));
            }
        }
        steps.push(step);
    }
    TopicPlan { steps, clashes }
}

fn exec_step(old: &Path, areas: &topic_files::Areas, step: &Step) -> ServiceResult<()> {
    let io = |what: &str, e: std::io::Error| ServiceError::Internal(format!("{what}: {e}"));
    let src = old.join(&step.from);
    let dest = step.dest(areas);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io("create folder", e))?;
    }
    for (rel, _) in &step.large {
        let to = areas.scratch.join(topic_files::OUT).join(rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io("create folder", e))?;
        }
        std::fs::rename(src.join(rel), &to).map_err(|e| io("move large file", e))?;
    }
    if step.merge && exists(&dest) && !dir_is_empty(&dest) {
        for child in child_names(&src) {
            std::fs::rename(src.join(&child), dest.join(&child)).map_err(|e| io("move entry", e))?;
        }
        return std::fs::remove_dir(&src).map_err(|e| io("remove emptied folder", e));
    }
    std::fs::rename(&src, &dest).map_err(|e| io(&format!("move {}", step.from), e))
}

fn describe_step(old: &Path, areas: &topic_files::Areas, step: &Step, readme_note: &str) -> String {
    let slash = if step.is_dir { "/" } else { "" };
    if step.note_readme {
        return format!("  NOTE {} -> topics.notes ({readme_note}), file -> {}", step.from, step.to_label());
    }
    let dest = step.dest(areas);
    if step.merge && exists(&dest) && !dir_is_empty(&dest) {
        return format!("  MERGE {}{slash} -> {}{slash} ({} entries)", step.from, step.to, child_names(&old.join(&step.from)).len());
    }
    let label = step.to_label();
    match label.split_once(' ') {
        Some((to, tag)) => format!("  MOVE {}{slash} -> {to}{slash} {tag}", step.from),
        None => format!("  MOVE {}{slash} -> {label}{slash}", step.from),
    }
}

fn legacy_target_map(rows: &[mq::LegacyFolder], legacy_dir: &Path, cfg: &crate::config::Config) -> HashMap<String, Target> {
    let mut m = HashMap::new();
    for r in rows {
        let p = Path::new(&r.path);
        if p.parent() != Some(legacy_dir) {
            continue;
        }
        let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        m.insert(name.clone(), Target { new_root: PathBuf::from(&r.topic_folder), scratch_root: topic_files::scratch_dir(cfg, r.topic_id), sort: entries::is_sort_folder(&name) });
    }
    m
}

fn make_rewriter<'a>(state: &AppState, home: &Path, resolve: &'a dyn Fn(&str) -> Option<Target>) -> ServiceResult<Rewriter<'a>> {
    let legacy = legacy_dir(&state.config)?;
    Ok(Rewriter { abs_prefix: legacy.display().to_string(), tilde_prefix: tilde_prefix(legacy, home), home: home.to_path_buf(), resolve })
}

async fn full_map(state: &AppState) -> ServiceResult<HashMap<String, Target>> {
    Ok(legacy_target_map(&mq::legacy_folders(&state.pool).await?, legacy_dir(&state.config)?, &state.config))
}

enum TopicResult {
    Moved,
    Skipped,
    Aborted,
}

async fn migrate_topic(state: &AppState, opts: &Opts, log: &mut Log, t: &q::TopicRow) -> ServiceResult<TopicResult> {
    let old = PathBuf::from(&t.folder);
    let areas = topic_files::Areas::of_default(&state.config, t.id);
    let new = areas.folder.clone();
    if t.folder == new.to_string_lossy() {
        return Ok(TopicResult::Skipped);
    }
    let base = old.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let sort = entries::is_sort_folder(&base);
    log.push(format!("TOPIC {} {}  {} -> {} (scratch {})", t.id, t.name, short(&old, &opts.home), short(&new, &opts.home), short(&areas.scratch, &opts.home)));
    let handoff_thread = match q::threads_of_topic(&state.pool, t.id).await?.first() {
        Some(th) => th.id.to_string(),
        None if !opts.dry_run && old.join(entries::HANDOFF).is_file() && !sort => q::insert_thread(&state.pool, t.id, None, &t.name, 0, crate::engine::EngineKind::DEFAULT.id(), now_ms()).await?.id.to_string(),
        None => "<new thread>".to_string(),
    };
    let plan = if old.exists() { plan_topic(&old, &areas, sort, state.config.large_file_bytes, &handoff_thread) } else { TopicPlan { steps: Vec::new(), clashes: Vec::new() } };
    if !old.exists() {
        log.push("  legacy folder is gone; only the database moves");
    }
    for c in &plan.clashes {
        log.push(format!("  CLASH {c}"));
    }
    if !plan.clashes.is_empty() {
        log.push("  ABORTED topic left untouched");
        return Ok(TopicResult::Aborted);
    }
    let readme_text = if sort {
        None
    } else {
        std::fs::read(old.join(entries::README)).or_else(|_| std::fs::read(areas.scratch.join(topic_files::TMP).join(entries::README))).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    let parsed = readme_text.as_deref().map(entries::parse_readme);
    let doc_page = parsed.as_ref().and_then(|p| p.doc_page.clone()).filter(|d| crate::services::topics::valid_doc_page(d, &state.config.docs_repos));
    let goal = parsed.as_ref().and_then(|p| p.goal.clone());
    let readme_note = format!("goal: {}; doc_page: {}", goal.as_deref().map(|g| format!("{g:?}")).unwrap_or_else(|| "none".into()), doc_page.as_deref().unwrap_or("none"));
    for step in &plan.steps {
        log.push(describe_step(&old, &areas, step, &readme_note));
        if !step.large.is_empty() {
            let mb = step.large.iter().map(|(_, n)| n).sum::<u64>() / (1024 * 1024);
            log.push(format!("  LARGE {}/: {} files, {mb} MB -> scratch out/", step.from, step.large.len()));
        }
    }
    for step in plan.steps.iter().filter(|s| s.scratch && s.to.starts_with("work/") && s.is_dir) {
        for (wt, _) in worktrees::find(&old.join(&step.from), 1) {
            let rel = wt.strip_prefix(old.join(&step.from)).unwrap_or(Path::new(""));
            log.push(format!("  REPAIR {} (git worktree repair)", Path::new(&step.to).join(rel).display()));
        }
    }
    for step in plan.steps.iter().filter(|s| s.from == ".venv") {
        log.push(format!("  WARN {} has absolute paths; recreate it when needed", step.to));
    }
    for step in plan.steps.iter().filter(|s| s.scratch && s.to.starts_with("work/") && !s.is_dir) {
        if let Ok(target) = std::fs::read_link(old.join(&step.from)) {
            if target.starts_with(legacy_dir(&state.config)?) {
                log.push(format!("  WARN {} is a symlink into the legacy folder", step.to));
            }
        }
    }
    if opts.dry_run {
        return Ok(TopicResult::Moved);
    }
    topic_files::ensure_layout(&areas).map_err(|e| ServiceError::Internal(format!("create folder: {e}")))?;
    for step in &plan.steps {
        exec_step(&old, &areas, step)?;
    }
    let here = HashMap::from([(base.clone(), Target { new_root: areas.folder.clone(), scratch_root: areas.scratch.clone(), sort })]);
    let legacy = legacy_dir(&state.config)?;
    let relocate = |p: &Path| map_cwd(p, legacy, &here);
    for (wt, kind) in worktrees::all_in(&areas.scratch.join(topic_files::WORK)) {
        match worktrees::repair(&wt, kind, &relocate) {
            Ok(()) => log.push(format!("  REPAIRED {}", wt.strip_prefix(&areas.scratch).unwrap_or(&wt).display())),
            Err(e) => log.push(format!("  WARN worktree {}: {e}", wt.strip_prefix(&areas.scratch).unwrap_or(&wt).display())),
        }
    }
    let notes = readme_text.as_deref().map(|r| entries::clip_notes(r, crate::services::topics::NOTES_MAX_BYTES)).filter(|n| !n.is_empty());
    mq::move_topic(&state.pool, t.id, &new.to_string_lossy(), goal.as_deref(), notes.as_deref(), doc_page.as_deref(), now_ms()).await?;
    if old.exists() && dir_is_empty(&old) {
        std::fs::remove_dir(&old).map_err(|e| ServiceError::Internal(format!("remove {}: {e}", old.display())))?;
    }
    Ok(TopicResult::Moved)
}

fn merge_memory(src: &Path, dst: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(dst)?;
    let mut clashes = 0;
    for name in child_names(src) {
        let from = src.join(&name);
        let to = dst.join(&name);
        if !exists(&to) {
            std::fs::rename(&from, &to)?;
        } else if is_real_dir(&from) && is_real_dir(&to) {
            clashes += merge_memory(&from, &to)?;
        } else if from.is_file() && to.is_file() && std::fs::read(&from)? == std::fs::read(&to)? {
            std::fs::remove_file(&from)?;
        } else {
            let (stem, ext) = match name.rsplit_once('.') {
                Some((s, e)) => (s.to_string(), format!(".{e}")),
                None => (name.clone(), String::new()),
            };
            let mut n = 0;
            let target = loop {
                let candidate = dst.join(if n == 0 { format!("{stem}.legacy{ext}") } else { format!("{stem}.legacy{n}{ext}") });
                if !exists(&candidate) {
                    break candidate;
                }
                n += 1;
            };
            std::fs::rename(&from, target)?;
            clashes += 1;
        }
    }
    std::fs::remove_dir(src)?;
    Ok(clashes)
}

fn map_cwd(cwd: &Path, legacy: &Path, map: &HashMap<String, Target>) -> Option<PathBuf> {
    let rel = cwd.strip_prefix(legacy).ok()?;
    let mut comps = rel.components();
    let name = comps.next()?.as_os_str().to_string_lossy().into_owned();
    let t = map.get(&name)?;
    let sub = comps.as_path().to_string_lossy().into_owned();
    Some(t.path(&entries::map_rel(&sub, t.sort, None)))
}

fn memory_moves(state: &AppState, legacy: &Path, map: &HashMap<String, Target>, found: &[crate::services::transcripts::Found]) -> Vec<(String, String)> {
    let cfg = &state.config;
    let project_dir_name = crate::engine::claude_code::transcript::project_dir_name;
    let mut by_dir: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for f in found.iter().filter(|f| crate::engine::profile_of(f.engine).is_some_and(|p| p.projects_layout)) {
        let (Some(parent), Some(cwd)) = (f.path.parent(), f.start_cwd.as_ref()) else { continue };
        if parent.parent() == Some(cfg.claude_projects_dir.as_path()) {
            by_dir.entry(parent.file_name().unwrap_or_default().to_string_lossy().into_owned()).or_default().push(PathBuf::from(cwd));
        }
    }
    let Ok(rd) = std::fs::read_dir(&cfg.claude_projects_dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.filter_map(|e| e.ok()) {
        let dir = e.file_name().to_string_lossy().into_owned();
        if !is_real_dir(&e.path().join("memory")) {
            continue;
        }
        let from_sessions = by_dir.get(&dir).and_then(|cwds| cwds.iter().find_map(|c| map_cwd(c, legacy, map)));
        let from_name = || {
            map.iter().find(|(name, _)| project_dir_name(&legacy.join(name)) == dir).map(|(_, t)| t.new_root.clone())
        };
        let Some(new_cwd) = from_sessions.or_else(from_name) else { continue };
        let target = project_dir_name(&new_cwd);
        if target != dir {
            out.push((dir, target));
        }
    }
    out
}

async fn orphans(state: &AppState, opts: &Opts, log: &mut Log, found: &[crate::services::transcripts::Found], map: &mut HashMap<String, Target>) -> ServiceResult<()> {
    let legacy = legacy_dir(&state.config)?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for f in found {
        let Some(cwd) = f.start_cwd.as_deref() else { continue };
        let Ok(rel) = Path::new(cwd).strip_prefix(legacy) else { continue };
        let Some(name) = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()) else { continue };
        if legacy.join(&name).exists() || q::topic_by_folder_prefix(&state.pool, &legacy.join(&name).to_string_lossy()).await?.is_some() {
            continue;
        }
        let n = counts.entry(name).or_insert(0);
        if f.agent_id.is_empty() {
            *n += 1;
        }
    }
    for (name, sessions) in counts {
        let old = legacy.join(&name);
        if opts.dry_run {
            log.push(format!("ORPHAN {name}: would create an archived topic, {sessions} sessions"));
            map.insert(name.clone(), Target { new_root: state.config.topics_dir.join("<new>"), scratch_root: state.config.scratch_dir.join("<new>"), sort: entries::is_sort_folder(&name) });
            continue;
        }
        let now = now_ms();
        let topic = match q::get_topic_by_name(&state.pool, &name).await? {
            Some(t) => t,
            None => {
                let t = q::create_in(&state.pool, &name, TopicKind::Task.as_str(), &state.config.topics_dir, state.config.permission_judge.new_topic_mode(), crate::engine::EngineKind::DEFAULT.id(), now).await?;
                topic_files::ensure_layout(&topic_files::Areas::of(&state.config, t.id, &t.folder)).map_err(|e| ServiceError::Internal(format!("create folder: {e}")))?;
                q::insert_thread(&state.pool, t.id, None, &name, 0, crate::engine::EngineKind::DEFAULT.id(), now).await?;
                q::set_topic_state(&state.pool, t.id, "archived", now).await?;
                t
            }
        };
        q::insert_folder(&state.pool, topic.id, &old.to_string_lossy(), "orphan", Some(now)).await?;
        map.insert(name.clone(), Target { new_root: PathBuf::from(&topic.folder), scratch_root: topic_files::scratch_dir(&state.config, topic.id), sort: entries::is_sort_folder(&name) });
        log.push(format!("ORPHAN {name}: archived topic {}, {sessions} sessions", topic.id));
    }
    Ok(())
}

async fn rewrite_texts(state: &AppState, opts: &Opts, log: &mut Log, map: &HashMap<String, Target>) -> ServiceResult<()> {
    let resolve = |n: &str| map.get(n).cloned();
    let rw = make_rewriter(state, &opts.home, &resolve)?;
    let needles = rw.needles();
    let mut items = mq::items_mentioning(&state.pool, &needles).await?;
    let mut notes = mq::notes_mentioning(&state.pool, &needles).await?;
    items.retain_mut(|i| {
        let before = (i.text.clone(), i.short.clone(), i.body.clone(), i.cmd.clone(), i.what.clone());
        i.text = rw.rewrite(&i.text).0;
        i.short = rw.rewrite(&i.short).0;
        i.body = i.body.as_deref().map(|b| rw.rewrite(b).0);
        i.cmd = i.cmd.as_deref().map(|b| rw.rewrite(b).0);
        i.what = i.what.as_deref().map(|b| rw.rewrite(b).0);
        before != (i.text.clone(), i.short.clone(), i.body.clone(), i.cmd.clone(), i.what.clone())
    });
    notes.retain_mut(|n| {
        let new = rw.rewrite(&n.notes).0;
        let changed = new != n.notes;
        n.notes = new;
        changed
    });
    if items.is_empty() && notes.is_empty() {
        return Ok(());
    }
    log.push(format!("TEXT {} items and {} topic notes with old paths{}", items.len(), notes.len(), if opts.dry_run { " (dry run)" } else { " rewritten" }));
    if !opts.dry_run {
        mq::write_texts(&state.pool, &items, &notes).await?;
    }
    Ok(())
}

pub async fn run(state: &AppState, procs: &dyn ProcessLister, opts: &Opts) -> ServiceResult<Report> {
    let legacy = legacy_dir(&state.config)?;
    let mut log = Log::new(opts.echo);
    let mut ok = true;
    let mut pre_ok = true;
    for c in preflight::run(state, procs, std::process::id()).await? {
        pre_ok &= c.ok;
        log.push(c.line());
    }
    if !pre_ok && !opts.dry_run {
        log.push("ABORT preflight failed; nothing was moved");
        return Ok(Report { lines: log.lines, ok: false });
    }
    ok &= pre_ok;
    if opts.dry_run {
        for (name, _) in unimported(state).await? {
            log.push(format!("IMPORT {name}: new folder, planned after the import (not shown in a dry run)"));
        }
    } else {
        let n = import_folders(state).await?;
        if n > 0 {
            log.push(format!("IMPORT {n} new folders"));
        }
    }
    let mut topics: Vec<q::TopicRow> = q::list_topics(&state.pool).await?.into_iter().filter(|t| Path::new(&t.folder).parent() == Some(legacy)).collect();
    topics.sort_by_key(|t| t.id);
    if let Some(only) = &opts.only {
        topics.retain(|t| &t.name == only || Path::new(&t.folder).file_name().is_some_and(|n| n.to_string_lossy() == *only));
        if topics.is_empty() {
            log.push(format!("ABORT no topic named {only} with a legacy folder"));
            return Ok(Report { lines: log.lines, ok: false });
        }
    }
    let mut moved = Vec::new();
    for t in &topics {
        match migrate_topic(state, opts, &mut log, t).await? {
            TopicResult::Aborted => ok = false,
            TopicResult::Moved => moved.push(t),
            TopicResult::Skipped => {}
        }
    }
    let mut map = full_map(state).await?;
    for t in moved {
        if let Some(name) = Path::new(&t.folder).file_name().map(|n| n.to_string_lossy().into_owned()) {
            map.entry(name.clone()).or_insert(Target { new_root: topic_files::topic_dir(&state.config, t.id), scratch_root: topic_files::scratch_dir(&state.config, t.id), sort: entries::is_sort_folder(&name) });
        }
    }
    let found = crate::services::transcripts::discover(&state.config);
    if opts.only.is_none() {
        orphans(state, opts, &mut log, &found, &mut map).await?;
    }
    for (from, to) in memory_moves(state, legacy, &map, &found) {
        let src = state.config.claude_projects_dir.join(&from).join("memory");
        if opts.dry_run {
            log.push(format!("MEMORY {from}/memory -> {to}/memory"));
            continue;
        }
        let dst = state.config.claude_projects_dir.join(&to).join("memory");
        let clashes = merge_memory(&src, &dst).map_err(|e| ServiceError::Internal(format!("memory {from}: {e}")))?;
        let note = if clashes > 0 { format!(" ({clashes} kept as .legacy files)") } else { String::new() };
        log.push(format!("MEMORY {from}/memory -> {to}/memory{note}"));
    }
    if opts.only.is_some() {
        log.push("TRUST skipped: --only never writes trust; run `nier migrate trust` once no claude process runs");
    } else {
        let running = preflight::claude_processes(&procs.processes(), std::process::id());
        if running.is_empty() {
            let (lines, trusted) = trust_lines(state, procs, opts)?;
            for line in lines {
                log.push(line);
            }
            ok &= trusted;
        } else {
            let pids: Vec<String> = running.iter().map(|p| p.pid.to_string()).collect();
            log.push(format!("TRUST {}: {} claude process(es) running (pid {}); run `nier migrate trust` once they are closed", if opts.dry_run { "would be skipped" } else { "skipped" }, running.len(), pids.join(" ")));
        }
    }
    rewrite_texts(state, opts, &mut log, &map).await?;
    if opts.only.is_none() && legacy.exists() {
        if opts.dry_run {
            log.push(format!("RMDIR {}", short(legacy, &opts.home)));
        } else if dir_is_empty(legacy) {
            std::fs::remove_dir(legacy).map_err(|e| ServiceError::Internal(format!("remove {}: {e}", legacy.display())))?;
            log.push(format!("RMDIR {}", short(legacy, &opts.home)));
        } else {
            log.push(format!("LEFT in {}: {}", short(legacy, &opts.home), child_names(legacy).join(" ")));
            ok = false;
        }
    }
    Ok(Report { lines: log.lines, ok })
}

fn trust_lines(state: &AppState, procs: &dyn ProcessLister, opts: &Opts) -> ServiceResult<(Vec<String>, bool)> {
    let path = &state.config.claude_json_path;
    let folders = crate::services::folder_trust::folders(&state.config);
    let mut out = Vec::new();
    if !opts.dry_run {
        let running = preflight::claude_processes(&procs.processes(), std::process::id());
        if !running.is_empty() {
            let pids: Vec<String> = running.iter().map(|p| p.pid.to_string()).collect();
            out.push(format!("TRUST refused: {} claude process(es) running (pid {}) may rewrite {}; quit them all, then run `nier migrate trust`", running.len(), pids.join(" "), short(path, &opts.home)));
            return Ok((out, false));
        }
        let mut missing = false;
        for dir in folders {
            missing |= matches!(trust::ensure(path, &dir.to_string_lossy(), true, opts.verify_wait)?, trust::Outcome::WouldAdd);
        }
        if missing && path.exists() {
            let copy = trust::backup(path, now_ms())?;
            out.push(format!("BACKUP {} -> {}", short(path, &opts.home), short(&copy, &opts.home)));
        }
    }
    for dir in folders {
        let folder = dir.to_string_lossy().into_owned();
        let shown = short(dir, &opts.home);
        out.push(match trust::ensure(path, &folder, opts.dry_run, opts.verify_wait)? {
            trust::Outcome::Already => format!("TRUST {shown} (already trusted)"),
            trust::Outcome::WouldAdd => format!("TRUST {shown} (would add)"),
            trust::Outcome::Added => format!("TRUST {shown}"),
        });
    }
    Ok((out, true))
}

pub fn trust_only(state: &AppState, procs: &dyn ProcessLister, opts: &Opts) -> ServiceResult<Report> {
    let mut log = Log::new(opts.echo);
    let (lines, ok) = trust_lines(state, procs, opts)?;
    for line in lines {
        log.push(line);
    }
    Ok(Report { lines: log.lines, ok })
}

pub async fn docs(state: &AppState, repos: &[PathBuf], opts: &Opts) -> ServiceResult<Report> {
    let mut log = Log::new(opts.echo);
    let map = full_map(state).await?;
    let resolve = |n: &str| map.get(n).cloned();
    let rw = make_rewriter(state, &opts.home, &resolve)?;
    let (changed, manual) = docs::run(repos, &opts.host, &opts.other_hosts, &rw, opts.dry_run, &mut log).map_err(|e| ServiceError::Internal(format!("docs rewrite: {e}")))?;
    log.push(format!("DOCS {changed} lines {}, {manual} MANUAL", if opts.dry_run { "would change" } else { "changed" }));
    Ok(Report { lines: log.lines, ok: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(root: &Path, files: &[&str]) {
        for f in files {
            let p = root.join(f);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            if f.ends_with('/') {
                std::fs::create_dir_all(&p).unwrap();
            } else {
                std::fs::write(&p, f).unwrap();
            }
        }
    }

    fn areas(d: &Path) -> topic_files::Areas {
        topic_files::Areas::new(d.join("new"), d.join("scratch"))
    }

    #[test]
    fn plan_maps_every_entry_kind_and_finds_clashes() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("old");
        let a = areas(d.path());
        tree(&old, &["in/a.txt", "out/b.html", "HANDOFF.md", "README.md", "plan.md", ".claude/s.json", "data/x.csv", ".venv/bin/p"]);
        tree(&a.folder, &["in/z.txt"]);
        tree(&a.scratch, &["work/plan.md"]);
        let plan = plan_topic(&old, &a, false, u64::MAX, "7");
        let by: HashMap<&str, &Step> = plan.steps.iter().map(|s| (s.from.as_str(), s)).collect();
        assert!(by["in"].merge && by["out"].merge && !by["in"].scratch);
        assert!(by["HANDOFF.md"].to.starts_with("handoffs/7/handoff-") && !by["HANDOFF.md"].scratch);
        assert_eq!((by["README.md"].to.as_str(), by["README.md"].scratch), ("README.md", false));
        assert!(by["README.md"].note_readme);
        assert_eq!((by[".claude"].to.as_str(), by[".claude"].scratch), (".claude", false));
        assert_eq!((by["data"].to.as_str(), by["data"].scratch), ("work/data", true));
        assert_eq!((by[".venv"].to.as_str(), by[".venv"].scratch), ("work/.venv", true));
        assert_eq!(plan.clashes, vec!["plan.md: work/plan.md exists in the target"]);
    }

    #[test]
    fn large_files_of_out_are_planned_for_scratch_out() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("old");
        let a = areas(d.path());
        tree(&old, &["out/small.txt", "out/sub/big.bin"]);
        std::fs::write(old.join("out/sub/big.bin"), vec![0u8; 100]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(old.join("out/sub/big.bin"), old.join("out/link.bin")).unwrap();
        let plan = plan_topic(&old, &a, false, 100, "7");
        let out = plan.steps.iter().find(|s| s.from == "out").unwrap();
        assert_eq!(out.large.iter().map(|(p, size)| (p.replace('\\', "/"), *size)).collect::<Vec<_>>(), [("sub/big.bin".to_string(), 100)]);
        exec_step(&old, &a, out).unwrap();
        assert!(a.scratch.join("out/sub/big.bin").exists() && a.folder.join("out/small.txt").exists());
        assert!(!a.folder.join("out/sub/big.bin").exists());
    }

    #[test]
    fn sort_topics_go_to_scratch_tmp() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("sort-1");
        let a = areas(d.path());
        tree(&old, &["in/a", "README.md", "x.json"]);
        let plan = plan_topic(&old, &a, true, u64::MAX, "7");
        assert!(plan.steps.iter().all(|s| s.to.starts_with("tmp/") && s.scratch && !s.merge));
    }

    #[test]
    fn exec_merges_into_a_non_empty_target_entry_by_entry() {
        let d = tempfile::tempdir().unwrap();
        let old = d.path().join("old");
        let a = areas(d.path());
        tree(&old, &["in/a.txt", "in/b.txt"]);
        tree(&a.folder, &["in/c.txt"]);
        let plan = plan_topic(&old, &a, false, u64::MAX, "7");
        exec_step(&old, &a, &plan.steps[0]).unwrap();
        assert_eq!(child_names(&a.folder.join("in")), vec!["a.txt", "b.txt", "c.txt"]);
        assert!(!old.join("in").exists());
    }

    #[test]
    fn memory_merge_keeps_both_on_a_clash_and_drops_identical_files() {
        let d = tempfile::tempdir().unwrap();
        let (src, dst) = (d.path().join("s"), d.path().join("d"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("MEMORY.md"), "old").unwrap();
        std::fs::write(dst.join("MEMORY.md"), "new").unwrap();
        std::fs::write(src.join("same.md"), "x").unwrap();
        std::fs::write(dst.join("same.md"), "x").unwrap();
        std::fs::write(src.join("only.md"), "o").unwrap();
        assert_eq!(merge_memory(&src, &dst).unwrap(), 1);
        assert_eq!(child_names(&dst), vec!["MEMORY.legacy.md", "MEMORY.md", "only.md", "same.md"]);
        assert_eq!(std::fs::read_to_string(dst.join("MEMORY.legacy.md")).unwrap(), "old");
        assert!(!src.exists());
    }

    #[test]
    fn cwd_mapping_uses_entry_rules() {
        let mut map = HashMap::new();
        map.insert("a".to_string(), Target { new_root: PathBuf::from("/n/1"), scratch_root: PathBuf::from("/s/1"), sort: false });
        let legacy = Path::new("/h/issues");
        assert_eq!(map_cwd(Path::new("/h/issues/a"), legacy, &map), Some(PathBuf::from("/n/1")));
        assert_eq!(map_cwd(Path::new("/h/issues/a/wt/x"), legacy, &map), Some(PathBuf::from("/s/1/work/wt/x")));
        assert_eq!(map_cwd(Path::new("/h/issues/a/in"), legacy, &map), Some(PathBuf::from("/n/1/in")));
        assert_eq!(map_cwd(Path::new("/h/issues/b"), legacy, &map), None);
        assert_eq!(map_cwd(Path::new("/elsewhere"), legacy, &map), None);
    }
}
