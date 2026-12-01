use crate::AppState;
use crate::db::topics as q;
use crate::error::ServiceResult;
use crate::services::topic_files::TMP;
use serde::Serialize;
use std::path::Path;
use utoipa::ToSchema;

pub const RETENTION_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct Deletion {
    pub topic_id: i64,
    pub path: String,
    pub age_days: i64,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RetentionReport {
    pub dry_run: bool,
    pub deletions: Vec<Deletion>,
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn newest_mtime(path: &Path) -> i64 {
    let Ok(meta) = path.symlink_metadata() else { return 0 };
    let mut newest = mtime_ms(&meta);
    if meta.is_dir()
        && let Ok(rd) = std::fs::read_dir(path)
    {
        for e in rd.filter_map(|e| e.ok()) {
            newest = newest.max(newest_mtime(&e.path()));
        }
    }
    newest
}

fn tmp_dir(folder: &Path) -> Option<std::path::PathBuf> {
    let tmp = folder.join(TMP);
    let meta = tmp.symlink_metadata().ok()?;
    (meta.is_dir() && !meta.file_type().is_symlink()).then_some(tmp)
}

pub fn plan_topic(topic_id: i64, folder: &Path, archived: bool, now: i64) -> Vec<Deletion> {
    let Some(tmp) = tmp_dir(folder) else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(&tmp) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.filter_map(|e| e.ok()) {
        let age_ms = now - newest_mtime(&e.path());
        if archived || age_ms > RETENTION_DAYS * DAY_MS {
            out.push(Deletion { topic_id, path: format!("{TMP}/{}", e.file_name().to_string_lossy()), age_days: age_ms.max(0) / DAY_MS });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

pub async fn plan(state: &AppState, now: i64) -> ServiceResult<Vec<Deletion>> {
    let mut out = Vec::new();
    for t in q::list_topics(&state.pool).await? {
        out.extend(plan_topic(t.id, Path::new(&t.folder), t.state == "archived", now));
    }
    Ok(out)
}

fn remove_entry(path: &Path) -> std::io::Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.is_dir() && !meta.file_type().is_symlink() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
}

pub fn apply_topic(folder: &Path, deletions: &[Deletion]) -> usize {
    let Some(tmp) = tmp_dir(folder) else { return 0 };
    let mut done = 0;
    for d in deletions {
        let Some(name) = d.path.strip_prefix(&format!("{TMP}/")) else { continue };
        if name.is_empty() || name.contains('/') || name == ".." || name == "." {
            continue;
        }
        match remove_entry(&tmp.join(name)) {
            Ok(()) => done += 1,
            Err(e) => tracing::warn!(error = %e, path = %d.path, topic = d.topic_id, "retention delete failed"),
        }
    }
    done
}

pub fn empty_tmp(folder: &Path) -> usize {
    let all = plan_topic(0, folder, true, crate::db::now_ms());
    apply_topic(folder, &all)
}

pub async fn apply(state: &AppState, deletions: &[Deletion]) -> ServiceResult<usize> {
    let mut done = 0;
    let mut ids: Vec<i64> = deletions.iter().map(|d| d.topic_id).collect();
    ids.sort();
    ids.dedup();
    for id in ids {
        let Some(topic) = q::get_topic(&state.pool, id).await? else { continue };
        let mine: Vec<Deletion> = deletions.iter().filter(|d| d.topic_id == id).cloned().collect();
        done += apply_topic(Path::new(&topic.folder), &mine);
    }
    Ok(done)
}

pub async fn run(state: &AppState, dry_run: bool, now: i64) -> ServiceResult<RetentionReport> {
    let deletions = plan(state, now).await?;
    if !dry_run {
        apply(state, &deletions).await?;
    }
    Ok(RetentionReport { dry_run, deletions })
}

pub fn spawn_daily(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if let Err(e) = run(&state, false, crate::db::now_ms()).await {
                tracing::warn!(error = %e, "retention failed");
            }
            tokio::time::sleep(std::time::Duration::from_secs(24 * 3600)).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn age(path: &Path, days: u64) {
        let f = std::fs::File::options().write(true).open(path).or_else(|_| std::fs::File::open(path)).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(days * 86_400)).unwrap();
    }

    fn setup() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("tmp")).unwrap();
        d
    }

    #[test]
    fn newest_mtime_looks_inside_directories() {
        let d = setup();
        let sub = d.path().join("tmp/dir");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("new.txt"), "x").unwrap();
        std::fs::write(sub.join("old.txt"), "x").unwrap();
        age(&sub.join("old.txt"), 90);
        age(&sub, 90);
        let newest = newest_mtime(&sub);
        assert!(crate::db::now_ms() - newest < DAY_MS);
    }

    #[test]
    fn plan_uses_the_thirty_day_line() {
        let d = setup();
        let tmp = d.path().join("tmp");
        std::fs::write(tmp.join("old"), "x").unwrap();
        std::fs::write(tmp.join("young"), "x").unwrap();
        age(&tmp.join("old"), 31);
        age(&tmp.join("young"), 29);
        let now = crate::db::now_ms();
        let plan = plan_topic(4, d.path(), false, now);
        assert_eq!(plan, vec![Deletion { topic_id: 4, path: "tmp/old".into(), age_days: 31 }]);
        let all = plan_topic(4, d.path(), true, now);
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn symlinked_tmp_and_missing_tmp_are_left_alone() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("keep"), "x").unwrap();
        age(&outside.path().join("keep"), 90);
        std::os::unix::fs::symlink(outside.path(), d.path().join("tmp")).unwrap();
        assert!(plan_topic(1, d.path(), true, crate::db::now_ms()).is_empty());
        assert_eq!(empty_tmp(d.path()), 0);
        assert!(outside.path().join("keep").exists());
        assert!(plan_topic(1, &d.path().join("nope"), true, 0).is_empty());
    }

    #[test]
    fn apply_removes_entries_and_never_follows_links() {
        let d = setup();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("keep"), "x").unwrap();
        let tmp = d.path().join("tmp");
        std::fs::create_dir_all(tmp.join("sub")).unwrap();
        std::fs::write(tmp.join("sub/f"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path(), tmp.join("link")).unwrap();
        std::fs::write(tmp.join("file"), "x").unwrap();
        assert_eq!(empty_tmp(d.path()), 3);
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
        assert!(outside.path().join("keep").exists());
    }

    #[test]
    fn apply_refuses_paths_outside_tmp() {
        let d = setup();
        std::fs::write(d.path().join("out.txt"), "x").unwrap();
        let bad = vec![
            Deletion { topic_id: 1, path: "out.txt".into(), age_days: 99 },
            Deletion { topic_id: 1, path: "tmp/../out.txt".into(), age_days: 99 },
            Deletion { topic_id: 1, path: "tmp/".into(), age_days: 99 },
        ];
        assert_eq!(apply_topic(d.path(), &bad), 0);
        assert!(d.path().join("out.txt").exists());
    }
}
