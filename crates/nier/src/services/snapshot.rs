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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn snapshot_is_a_whole_database_replaced_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("nier.db");
        let pool = crate::db::connect(&db).await.unwrap();
        sqlx::query("CREATE TABLE probe (v INTEGER)").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO probe VALUES (1)").execute(&pool).await.unwrap();
        let out = write(&db).await.unwrap();
        assert_eq!(out, dir.path().join("snapshot/nier.db"));
        sqlx::query("INSERT INTO probe VALUES (2)").execute(&pool).await.unwrap();
        write(&db).await.unwrap();
        assert!(!dir.path().join("snapshot/nier.db.tmp").exists());
        let copy = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=ro", out.display())).await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM probe").fetch_one(&copy).await.unwrap();
        assert_eq!(n, 2);
    }
}
