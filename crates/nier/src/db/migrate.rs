use super::{DbError, Pool};
use sqlx::FromRow;

#[derive(Clone, Debug, FromRow)]
pub struct LegacyFolder {
    pub path: String,
    pub kind: String,
    pub topic_id: i64,
    pub topic_name: String,
    pub topic_folder: String,
}

#[derive(Clone, Debug, FromRow)]
pub struct ItemTexts {
    pub id: i64,
    pub text: String,
    pub short: String,
    pub body: Option<String>,
    pub cmd: Option<String>,
    pub what: Option<String>,
}

#[derive(Clone, Debug, FromRow)]
pub struct NotesRow {
    pub id: i64,
    pub notes: String,
}

pub async fn legacy_folders(pool: &Pool) -> Result<Vec<LegacyFolder>, DbError> {
    sqlx::query_as(
        "SELECT f.path AS path, f.kind AS kind, t.id AS topic_id, t.name AS topic_name, t.folder AS topic_folder
         FROM topic_folders f JOIN topics t ON t.id = f.topic_id WHERE f.kind IN ('legacy', 'orphan') ORDER BY f.id",
    )
    .fetch_all(pool)
    .await
}

pub async fn move_topic(pool: &Pool, id: i64, new_path: &str, goal: Option<&str>, notes: Option<&str>, doc_page: Option<&str>, now: i64) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    super::topics::set_folder_in(&mut tx, id, new_path, now).await?;
    sqlx::query("UPDATE topics SET goal = COALESCE(goal, ?), notes = COALESCE(notes, ?), doc_page = COALESCE(doc_page, ?) WHERE id = ?")
        .bind(goal)
        .bind(notes)
        .bind(doc_page)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn items_mentioning(pool: &Pool, needles: &[String]) -> Result<Vec<ItemTexts>, DbError> {
    let mut out: Vec<ItemTexts> = Vec::new();
    for needle in needles {
        let like = format!("%{}%", needle.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let rows: Vec<ItemTexts> = sqlx::query_as(
            "SELECT id, text, short, body, cmd, what FROM items
             WHERE text LIKE ?1 ESCAPE '\\' OR short LIKE ?1 ESCAPE '\\' OR body LIKE ?1 ESCAPE '\\' OR cmd LIKE ?1 ESCAPE '\\' OR what LIKE ?1 ESCAPE '\\'",
        )
        .bind(like)
        .fetch_all(pool)
        .await?;
        for r in rows {
            if !out.iter().any(|o| o.id == r.id) {
                out.push(r);
            }
        }
    }
    Ok(out)
}

pub async fn notes_mentioning(pool: &Pool, needles: &[String]) -> Result<Vec<NotesRow>, DbError> {
    let mut out: Vec<NotesRow> = Vec::new();
    for needle in needles {
        let like = format!("%{}%", needle.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let rows: Vec<NotesRow> = sqlx::query_as("SELECT id, notes FROM topics WHERE notes LIKE ? ESCAPE '\\'").bind(like).fetch_all(pool).await?;
        for r in rows {
            if !out.iter().any(|o| o.id == r.id) {
                out.push(r);
            }
        }
    }
    Ok(out)
}

pub async fn write_texts(pool: &Pool, items: &[ItemTexts], notes: &[NotesRow]) -> Result<(), DbError> {
    let mut tx = super::begin_write(pool).await?;
    for i in items {
        sqlx::query("UPDATE items SET text = ?, short = ?, body = ?, cmd = ?, what = ? WHERE id = ?")
            .bind(&i.text)
            .bind(&i.short)
            .bind(&i.body)
            .bind(&i.cmd)
            .bind(&i.what)
            .bind(i.id)
            .execute(&mut *tx)
            .await?;
    }
    for n in notes {
        sqlx::query("UPDATE topics SET notes = ? WHERE id = ?").bind(&n.notes).bind(n.id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
