use std::path::{Path, PathBuf};

pub fn path_for(db: &Path) -> PathBuf {
    db.parent().unwrap_or(Path::new(".")).join("snapshot").join("nier.db")
}

pub async fn write(db: &Path) -> Result<PathBuf, String> {
    let dest = path_for(db);
    let dir = dest.parent().unwrap_or(Path::new(".")).to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = dir.join("nier.db.tmp");
    let _ = std::fs::remove_file(&tmp);
    if let Err(e) = crate::db::vacuum_into(db, &tmp).await {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("snapshot failed: {e}"));
    }
    std::fs::rename(&tmp, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(dest)
}
