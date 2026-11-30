use super::{DbError, Pool};

pub struct Recorded {
    pub count: i64,
    pub first_seen: bool,
    pub last_reported: i64,
}

pub async fn record(pool: &Pool, fingerprint: &str, kind: &str, now: i64) -> Result<Recorded, DbError> {
    let existing: Option<(i64, i64)> = sqlx::query_as("SELECT count, reported FROM bugs WHERE fingerprint = ?").bind(fingerprint).fetch_optional(pool).await?;
    match existing {
        None => {
            sqlx::query("INSERT INTO bugs (fingerprint, kind, first, last, count, reported) VALUES (?, ?, ?, ?, 1, 0)").bind(fingerprint).bind(kind).bind(now).bind(now).execute(pool).await?;
            Ok(Recorded { count: 1, first_seen: true, last_reported: 0 })
        }
        Some((count, reported)) => {
            sqlx::query("UPDATE bugs SET last = ?, count = count + 1 WHERE fingerprint = ?").bind(now).bind(fingerprint).execute(pool).await?;
            Ok(Recorded { count: count + 1, first_seen: false, last_reported: reported })
        }
    }
}

pub async fn mark_reported(pool: &Pool, fingerprint: &str, now: i64) -> Result<(), DbError> {
    sqlx::query("UPDATE bugs SET reported = ? WHERE fingerprint = ?").bind(now).bind(fingerprint).execute(pool).await?;
    Ok(())
}

pub async fn count_of(pool: &Pool, fingerprint: &str) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar("SELECT count FROM bugs WHERE fingerprint = ?").bind(fingerprint).fetch_optional(pool).await?.unwrap_or(0))
}
