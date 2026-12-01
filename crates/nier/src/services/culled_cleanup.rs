use crate::AppState;
use crate::db::transcripts::{self as q, TranscriptRow};
use crate::error::ServiceResult;
use serde::Serialize;
use std::path::{Path, PathBuf};
use utoipa::ToSchema;

pub const RETENTION_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct CulledReport {
    pub dry_run: bool,
    pub sessions: usize,
    pub files: usize,
    pub bytes: i64,
    pub skipped: usize,
}

#[derive(Debug, Default, PartialEq)]
struct Targets {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

fn is_plain(path: &Path, want_dir: bool) -> bool {
    path.symlink_metadata().is_ok_and(|m| !m.file_type().is_symlink() && if want_dir { m.is_dir() } else { m.is_file() })
}

fn has_no_dots(path: &Path) -> bool {
    path.is_absolute() && path.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::RootDir))
}

fn under_roots(path: &Path, roots: &[&Path]) -> bool {
    has_no_dots(path) && roots.iter().any(|r| has_no_dots(r) && path != *r && path.starts_with(r))
}

fn roots_of<'a>(engine: &str, cfg: &'a crate::config::Config) -> Vec<&'a Path> {
    match engine {
        "claude-code" => vec![cfg.claude_projects_dir.as_path()],
        "pi" => vec![cfg.pi_sessions_dir.as_path()],
        "codex" => cfg.codex_sessions_dirs.iter().map(PathBuf::as_path).collect(),
        _ => Vec::new(),
    }
}

fn targets_of(row: &TranscriptRow, cfg: &crate::config::Config) -> Targets {
    let mut t = Targets::default();
    if row.path.is_empty() || row.cull_reason.as_deref() == Some("mirror") {
        return t;
    }
    let path = PathBuf::from(&row.path);
    let roots = roots_of(&row.engine, cfg);
    if !under_roots(&path, &roots) || path.extension().is_none_or(|e| e != "jsonl") {
        return t;
    }
    if is_plain(&path, false) {
        t.files.push(path.clone());
    }
    if row.engine == "claude-code" && row.parent_id.is_none() {
        let sibling = path.with_extension("");
        if sibling != path && under_roots(&sibling, &roots) && is_plain(&sibling, true) {
            t.dirs.push(sibling);
        }
    }
    t
}

fn dir_stats(dir: &Path) -> (usize, i64) {
    let (mut n, mut bytes) = (0, 0);
    let Ok(rd) = std::fs::read_dir(dir) else { return (0, 0) };
    for e in rd.filter_map(|e| e.ok()) {
        let Ok(meta) = e.path().symlink_metadata() else { continue };
        if meta.is_dir() {
            let (a, b) = dir_stats(&e.path());
            n += a;
            bytes += b;
        } else {
            n += 1;
            bytes += meta.len() as i64;
        }
    }
    (n, bytes)
}

fn stats(t: &Targets) -> (usize, i64) {
    let mut n = t.files.len();
    let mut bytes: i64 = t.files.iter().filter_map(|f| f.symlink_metadata().ok()).map(|m| m.len() as i64).sum();
    for d in &t.dirs {
        let (a, b) = dir_stats(d);
        n += a;
        bytes += b;
    }
    (n, bytes)
}

fn delete(t: &Targets) -> std::io::Result<()> {
    for f in &t.files {
        match std::fs::remove_file(f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    for d in &t.dirs {
        match std::fs::remove_dir_all(d) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

pub async fn run(state: &AppState, dry_run: bool, now: i64) -> ServiceResult<CulledReport> {
    let cutoff = now - RETENTION_DAYS * DAY_MS;
    let mut report = CulledReport { dry_run, sessions: 0, files: 0, bytes: 0, skipped: 0 };
    for row in q::culled_due(&state.pool, cutoff).await? {
        let parent_targets = targets_of(&row, &state.config);
        let mut all = vec![parent_targets];
        for child in q::children(&state.pool, row.id).await? {
            all.push(targets_of(&child, &state.config));
        }
        let dirs: Vec<PathBuf> = all.iter().flat_map(|t| t.dirs.clone()).collect();
        for t in &mut all {
            t.files.retain(|f| !dirs.iter().any(|d| f.starts_with(d)));
        }
        let (mut files, mut bytes) = (0, 0);
        for t in &all {
            let (n, b) = stats(t);
            files += n;
            bytes += b;
        }
        if !dry_run {
            let done = all.iter().try_for_each(delete);
            if let Err(e) = done {
                tracing::warn!(error = %e, transcript = row.id, "culled cleanup failed");
                report.skipped += 1;
                continue;
            }
            q::mark_raw_deleted(&state.pool, row.id, now).await?;
        }
        report.sessions += 1;
        report.files += files;
        report.bytes += bytes;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn row(engine: &str, path: &Path, parent: Option<i64>) -> TranscriptRow {
        TranscriptRow { id: 1, engine: engine.into(), session_id: "s".into(), agent_id: String::new(), parent_id: parent, path: path.to_string_lossy().into_owned(), start_cwd: None, origin: "terminal".into(), state: "culled".into(), cull_reason: None, topic_id: None, thread_id: None, started: 0, ended: None, title: None, user_msgs: 0, bytes: 0, first_user: None, imported_offset: 0, scanned: 0 }
    }

    fn cfg(d: &Path) -> Config {
        Config::for_dir(d)
    }

    #[test]
    fn claude_targets_are_the_file_and_the_sibling_dir_under_the_root() {
        let d = tempfile::tempdir().unwrap();
        let c = cfg(d.path());
        let f = c.claude_projects_dir.join("p/s.jsonl");
        std::fs::create_dir_all(c.claude_projects_dir.join("p/s/subagents")).unwrap();
        std::fs::write(&f, "x").unwrap();
        let t = targets_of(&row("claude-code", &f, None), &c);
        assert_eq!((t.files.len(), t.dirs.len()), (1, 1));
        let sub = c.claude_projects_dir.join("p/s/subagents/agent-a.jsonl");
        std::fs::write(&sub, "x").unwrap();
        let ts = targets_of(&row("claude-code", &sub, Some(1)), &c);
        assert_eq!((ts.files.len(), ts.dirs.len()), (1, 0));
    }

    #[test]
    fn paths_outside_the_roots_or_with_dots_or_symlinks_are_ignored() {
        let d = tempfile::tempdir().unwrap();
        let c = cfg(d.path());
        let outside = d.path().join("elsewhere/s.jsonl");
        std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
        std::fs::write(&outside, "x").unwrap();
        assert_eq!(targets_of(&row("claude-code", &outside, None), &c), Targets::default());
        assert_eq!(targets_of(&row("pi", &c.claude_projects_dir.join("p/s.jsonl"), None), &c), Targets::default());
        std::fs::create_dir_all(&c.claude_projects_dir).unwrap();
        let sneaky = c.claude_projects_dir.join("../elsewhere/s.jsonl");
        assert_eq!(targets_of(&row("claude-code", &sneaky, None), &c), Targets::default());
        let link = c.claude_projects_dir.join("p/l.jsonl");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert_eq!(targets_of(&row("claude-code", &link, None), &c), Targets::default());
        assert_eq!(targets_of(&row("claude-code", Path::new(""), None), &c), Targets::default());
        assert_eq!(targets_of(&row("claude-code", &c.claude_projects_dir, None), &c), Targets::default());
    }

    #[test]
    fn mirror_files_belong_to_agent_resume_and_are_never_targets() {
        let d = tempfile::tempdir().unwrap();
        let c = cfg(d.path());
        let f = c.pi_sessions_dir.join("p/s.jsonl");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "x").unwrap();
        let mut r = row("pi", &f, None);
        assert_eq!(targets_of(&r, &c).files.len(), 1);
        r.cull_reason = Some("mirror".into());
        assert_eq!(targets_of(&r, &c), Targets::default());
    }

    #[test]
    fn codex_roots_are_all_listed_and_the_sibling_dir_is_claude_only() {
        let d = tempfile::tempdir().unwrap();
        let c = cfg(d.path());
        let f = c.codex_sessions_dirs[1].join("2026/a.jsonl");
        std::fs::create_dir_all(c.codex_sessions_dirs[1].join("2026/a")).unwrap();
        std::fs::write(&f, "x").unwrap();
        let t = targets_of(&row("codex", &f, None), &c);
        assert_eq!((t.files.len(), t.dirs.len()), (1, 0));
    }
}
