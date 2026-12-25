use crate::AppState;
use crate::db::topics as q;
use crate::error::ServiceResult;
use crate::services::topic_files::{self, Areas};
use serde::Serialize;
use std::path::{Path, PathBuf};
use utoipa::ToSchema;

#[derive(Clone, Debug, Serialize, ToSchema, PartialEq)]
pub struct LargeMove {
    pub topic_id: i64,
    pub path: String,
    pub size: i64,
    pub to: String,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct LargeReport {
    pub dry_run: bool,
    pub moves: Vec<LargeMove>,
    pub moved: usize,
    pub bytes: i64,
}

pub const STATUS_PLANNED: &str = "planned";
pub const STATUS_MOVED: &str = "moved";
pub const STATUS_EXISTS: &str = "skipped: target exists";
pub const STATUS_FAILED: &str = "failed";

const NEVER_TOUCHED: [&str; 4] = [".git", ".venv", "node_modules", "target"];

fn walk(base: &Path, dir: &Path, min: u64, out: &mut Vec<(String, u64)>) {
    if dir.join(".git").symlink_metadata().is_ok() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.filter_map(|e| e.ok()) {
        if NEVER_TOUCHED.iter().any(|n| e.file_name() == *n) {
            continue;
        }
        let path = e.path();
        let Ok(meta) = path.symlink_metadata() else { continue };
        let rel = crate::platform::dirs::slashed(path.strip_prefix(base).unwrap_or(&path));
        if meta.is_dir() {
            walk(base, &path, min, out);
        } else if meta.is_file() && meta.len() >= min {
            out.push((rel, meta.len()));
        }
    }
}

pub fn target_rel(rel: &str) -> String {
    match rel.strip_prefix("out/") {
        Some(rest) => format!("{}/{rest}", topic_files::SCRATCH_OUT),
        None => format!("{}/{rel}", topic_files::WORK),
    }
}

fn target_path(scratch: &Path, rel: &str) -> PathBuf {
    match rel.strip_prefix("out/") {
        Some(rest) => scratch.join(topic_files::OUT).join(rest),
        None => scratch.join(topic_files::WORK).join(rel),
    }
}

pub fn plan_topic(topic_id: i64, areas: &Areas, min: u64) -> Vec<LargeMove> {
    let mut found = Vec::new();
    let out = areas.folder.join(topic_files::OUT);
    if out.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        walk(&areas.folder, &out, min, &mut found);
    }
    found.sort();
    found
        .into_iter()
        .map(|(rel, size)| {
            let exists = std::fs::symlink_metadata(target_path(&areas.scratch, &rel)).is_ok();
            LargeMove { topic_id, to: target_rel(&rel), path: rel, size: size as i64, status: if exists { STATUS_EXISTS } else { STATUS_PLANNED }.into() }
        })
        .collect()
}

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)?;
    if std::fs::metadata(from)?.len() != std::fs::metadata(to)?.len() {
        let _ = std::fs::remove_file(to);
        return Err(std::io::Error::other("copy size mismatch"));
    }
    std::fs::remove_file(from)
}

pub fn apply_topic(areas: &Areas, moves: &mut [LargeMove]) {
    for m in moves.iter_mut().filter(|m| m.status == STATUS_PLANNED) {
        let from = areas.folder.join(&m.path);
        let to = target_path(&areas.scratch, &m.path);
        let still_regular = from.symlink_metadata().is_ok_and(|x| x.is_file());
        if !still_regular || std::fs::symlink_metadata(&to).is_ok() {
            m.status = STATUS_EXISTS.into();
            continue;
        }
        match move_file(&from, &to) {
            Ok(()) => m.status = STATUS_MOVED.into(),
            Err(e) => {
                tracing::warn!(error = %e, topic = m.topic_id, "large file move failed");
                m.status = STATUS_FAILED.into();
            }
        }
    }
}

pub async fn run(state: &AppState, dry_run: bool) -> ServiceResult<LargeReport> {
    let mut moves = Vec::new();
    for t in q::list_topics(&state.pool).await? {
        if !Path::new(&t.folder).starts_with(&state.config.topics_dir) {
            continue;
        }
        let areas = Areas::of(&state.config, t.id, &t.folder);
        let mut found = plan_topic(t.id, &areas, state.config.large_file_bytes);
        if !dry_run {
            apply_topic(&areas, &mut found);
        }
        moves.extend(found);
    }
    let moved = moves.iter().filter(|m| m.status == STATUS_MOVED).count();
    let bytes = moves.iter().filter(|m| m.status == STATUS_MOVED || (dry_run && m.status == STATUS_PLANNED)).map(|m| m.size).sum();
    Ok(LargeReport { dry_run, moves, moved, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx() -> (tempfile::TempDir, Areas) {
        let d = tempfile::tempdir().unwrap();
        let a = Areas::new(d.path().join("t"), d.path().join("s"));
        topic_files::ensure_layout(&a).unwrap();
        (d, a)
    }

    fn big(p: &Path, n: usize) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![1u8; n]).unwrap();
    }

    #[test]
    fn targets_follow_the_area() {
        assert_eq!(target_rel("out/v/a.mp4"), "scratch-out/v/a.mp4");
        assert_eq!(target_rel("pending/a.bin"), "work/pending/a.bin");
    }

    #[test]
    fn plan_looks_only_in_out_and_skips_tool_dirs_symlinks_and_small_files() {
        let (_d, a) = fx();
        big(&a.folder.join("in/huge.bin"), 20);
        big(&a.folder.join(".claude/huge.bin"), 20);
        big(&a.folder.join("out/v.mp4"), 20);
        big(&a.folder.join("out/small"), 5);
        big(&a.folder.join("handoffs/h.md"), 20);
        big(&a.folder.join("pending/p.bin"), 20);
        big(&a.folder.join("repo/data.bin"), 20);
        for dir in [".git", ".venv", "node_modules", "target"] {
            big(&a.folder.join("out/proj").join(dir).join("blob.bin"), 20);
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(a.folder.join("out/v.mp4"), a.folder.join("out/link")).unwrap();
        let plan = plan_topic(3, &a, 10);
        let got: Vec<(&str, &str)> = plan.iter().map(|m| (m.path.as_str(), m.to.as_str())).collect();
        assert_eq!(got, vec![("out/v.mp4", "scratch-out/v.mp4")]);
    }

    #[test]
    fn plan_skips_git_working_trees_under_out() {
        let (_d, a) = fx();
        big(&a.folder.join("out/clone/video.mp4"), 20);
        big(&a.folder.join("out/clone/deep/data.bin"), 20);
        std::fs::create_dir_all(a.folder.join("out/clone/.git")).unwrap();
        big(&a.folder.join("out/wt/build.bin"), 20);
        std::fs::write(a.folder.join("out/wt/.git"), "gitdir: /elsewhere/.git/worktrees/wt\n").unwrap();
        big(&a.folder.join("out/plain/v.mp4"), 20);
        let got: Vec<String> = plan_topic(3, &a, 10).into_iter().map(|m| m.path).collect();
        assert_eq!(got, vec!["out/plain/v.mp4"]);
        std::fs::create_dir_all(a.folder.join("out/.git")).unwrap();
        assert!(plan_topic(3, &a, 10).is_empty(), "an out/ that is itself a working tree is left alone");
    }

    #[test]
    fn apply_moves_keeps_existing_targets_and_leaves_the_rest() {
        let (_d, a) = fx();
        big(&a.folder.join("out/v.mp4"), 20);
        big(&a.folder.join("out/w.mp4"), 20);
        big(&a.scratch.join("out/w.mp4"), 3);
        big(&a.folder.join("pending/x.bin"), 20);
        let mut plan = plan_topic(1, &a, 10);
        apply_topic(&a, &mut plan);
        let st: Vec<(&str, &str)> = plan.iter().map(|m| (m.path.as_str(), m.status.as_str())).collect();
        assert_eq!(st, vec![("out/v.mp4", STATUS_MOVED), ("out/w.mp4", STATUS_EXISTS)]);
        assert!(a.scratch.join("out/v.mp4").exists() && !a.folder.join("out/v.mp4").exists());
        assert!(a.folder.join("out/w.mp4").exists());
        assert!(a.folder.join("pending/x.bin").exists());
    }
}
