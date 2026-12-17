use super::FileMove;
use crate::error::{ServiceError, ServiceResult};
use crate::services::migrate::worktrees::{self, Kind};
use crate::services::topic_files;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

fn is_work_entry(from: &str) -> bool {
    Path::new(from).parent().and_then(Path::file_name).is_some_and(|n| n == topic_files::WORK)
}

pub(super) fn work_pairs<'a>(moves: impl IntoIterator<Item = &'a FileMove>, back: bool) -> Vec<(PathBuf, PathBuf)> {
    moves
        .into_iter()
        .filter(|m| is_work_entry(&m.from))
        .map(|m| if back { (PathBuf::from(&m.to), PathBuf::from(&m.from)) } else { (PathBuf::from(&m.from), PathBuf::from(&m.to)) })
        .collect()
}

/// Runs `git worktree repair` on the worktrees and repositories found in moved `work/` entries (old, new); returns one WARN line per failure.
pub(super) async fn repair_moved_worktrees(pairs: Vec<(PathBuf, PathBuf)>) -> Vec<String> {
    tokio::task::spawn_blocking(move || repair_blocking(&pairs)).await.unwrap_or_else(|e| vec![format!("WARN worktree repair did not finish: {e}")])
}

fn repair_blocking(pairs: &[(PathBuf, PathBuf)]) -> Vec<String> {
    let relocate = |p: &Path| pairs.iter().find_map(|(old, new)| p.strip_prefix(old).ok().map(|r| new.join(r)));
    let mut found: Vec<(PathBuf, Kind)> = pairs.iter().flat_map(|(_, new)| worktrees::find(new, 1)).collect();
    found.sort_by_key(|(_, kind)| *kind == Kind::Repo);
    let mut warns = Vec::new();
    for (wt, kind) in found {
        if let Err(e) = worktrees::repair(&wt, kind, &relocate) {
            tracing::warn!(worktree = %wt.display(), error = %e, "git worktree repair failed after a move");
            warns.push(format!("WARN worktree {}: {e}", wt.display()));
        }
    }
    let unlocate = |p: &Path| pairs.iter().find_map(|(old, new)| p.strip_prefix(new).ok().map(|r| old.join(r)));
    for (_, new) in pairs {
        warns.extend(worktrees::repair_submodules(new, &unlocate));
    }
    warns
}

pub(super) async fn undo_moves(todo: &[&FileMove]) -> ServiceResult<Vec<String>> {
    let (done, result) = move_back(todo);
    let warns = repair_moved_worktrees(work_pairs(done, true)).await;
    result.map(|()| warns)
}

pub(super) fn move_back<'a>(todo: &[&'a FileMove]) -> (Vec<&'a FileMove>, ServiceResult<()>) {
    let mut parents = HashSet::new();
    let mut done: Vec<&FileMove> = Vec::new();
    let result = (|| -> ServiceResult<()> {
        for m in todo {
            if let Some(parent) = Path::new(&m.from).parent() {
                std::fs::create_dir_all(parent).map_err(|e| ServiceError::Internal(format!("moving files back failed: {e}")))?;
            }
            std::fs::rename(&m.to, &m.from).map_err(|e| ServiceError::Internal(format!("moving files back failed: {e}")))?;
            done.push(m);
            if let Some(p) = Path::new(&m.to).parent() {
                parents.insert(p.to_path_buf());
            }
        }
        Ok(())
    })();
    for p in parents {
        let _ = std::fs::remove_dir(p);
    }
    (done, result)
}
