mod common;
use nier::config::Config;
use nier::db::items::{NewItem, Owner};
use nier::db::item_wake::set_wait;
use nier::services::topic_export::{self, ExportOpts};
use nier::services::topic_import::{self, ImportOpts};

async fn agent_todo(env: &common::Env, topic: i64, thread: Option<i64>, text: &str) -> i64 {
    let n = NewItem { kind: "later".into(), short: text.into(), text: text.into(), topic_id: Some(topic), thread_id: thread, allow_other: true, owner: Owner::Agent, ..Default::default() };
    nier::services::items::create(&env.state, n).await.unwrap().id
}

async fn topic_of(env: &common::Env, thread: i64) -> i64 {
    nier::db::topics::get_thread(&env.state.pool, thread).await.unwrap().unwrap().topic_id
}

async fn row(pool: &sqlx::SqlitePool, short: &str) -> (i64, Option<i64>, Option<i64>, Option<i64>) {
    sqlx::query_as("SELECT id, not_before, after_item, woken_at FROM items WHERE short = ?").bind(short).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn an_imported_topic_keeps_its_waits_and_drops_links_that_stayed_behind() {
    let env = common::env_with(|c| c.http_addr = "127.0.0.1:1".into()).await;
    let alpha = topic_of(&env, env.new_thread("alpha").await).await;
    let beta = topic_of(&env, env.new_thread("beta").await).await;
    let outside = agent_todo(&env, beta, None, "outside").await;
    let first = agent_todo(&env, alpha, None, "first").await;
    let dangling = agent_todo(&env, alpha, None, "dangling").await;
    let last = agent_todo(&env, alpha, None, "last").await;
    let pool = &env.state.pool;
    assert!(set_wait(pool, first, Some(500), Some(last), 1).await.unwrap(), "a link to a higher id");
    assert!(set_wait(pool, dangling, None, Some(outside), 1).await.unwrap());
    sqlx::query("UPDATE items SET woken_at = 7 WHERE id = ?").bind(first).execute(pool).await.unwrap();

    let out_dir = tempfile::tempdir().unwrap();
    let bundle = out_dir.path().join("bundle.tar");
    let opts = ExportOpts { topics: vec![alpha], out: bundle.clone(), force: false, with_scratch: false, home: env.dir.path().to_path_buf() };
    topic_export::run(&env.state.config, &opts).await.unwrap();

    let tdir = tempfile::tempdir().unwrap();
    let mut tcfg = Config::for_dir(tdir.path());
    tcfg.http_addr = "127.0.0.1:1".into();
    let tpool = nier::db::connect(&tcfg.db_path).await.unwrap();
    for sql in ["INSERT INTO topics (id, name, kind, state, folder, created, updated) VALUES (9, 'here', 'task', 'active', '/e/9', 1, 1)", "INSERT INTO items (id, kind, text, short, topic_id, created, updated) VALUES (40, 'later', 'mine', 'mine', 9, 1, 1)"] {
        sqlx::query(sql).execute(&tpool).await.unwrap();
    }
    topic_import::run(&tcfg, &ImportOpts { bundle, dry_run: false, home: tdir.path().to_path_buf() }).await.unwrap();

    let new_last = row(&tpool, "last").await.0;
    let got = row(&tpool, "first").await;
    assert!(new_last > 40);
    assert_eq!((got.1, got.2, got.3), (Some(500), Some(new_last), None));
    assert_eq!(row(&tpool, "dangling").await.2, None);
}
