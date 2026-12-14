use nier::services::snapshot::write;

#[tokio::test]
async fn snapshot_is_a_whole_database_replaced_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("nier.db");
    let pool = nier::db::connect(&db).await.unwrap();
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
