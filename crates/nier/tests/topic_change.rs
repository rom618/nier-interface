mod common;
use nier::db::agent as agent_q;
use nier::services::conversation::{self, Append};
use nier::services::topic_change::{self, Change};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct T {
    id: i64,
    thread: i64,
    folder: PathBuf,
}

async fn topic(env: &common::Env, name: &str, kind: &str) -> T {
    let (s, t) = env.call("POST", "/api/topics", Some(json!({"name": name, "kind": kind}))).await;
    assert_eq!(s, 200, "{t}");
    T { id: t["id"].as_i64().unwrap(), thread: t["threads"][0]["id"].as_i64().unwrap(), folder: PathBuf::from(t["folder"].as_str().unwrap()) }
}

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

async fn say(env: &common::Env, thread: i64, text: &str, ts: i64) {
    conversation::append(&env.state, Append { thread_id: thread, kind: "user_text", role: "user", body: json!({"text": text}), internal: false, source_uuid: None, ts: Some(ts) }).await.unwrap();
}

async fn topic_row(env: &common::Env, id: i64) -> Value {
    let (_, list) = env.call("GET", "/api/topics", None).await;
    list.as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone()
}

async fn apply(env: &common::Env, id: i64, change: Change) -> topic_change::ChangeOut {
    topic_change::apply(&env.state, id, change, "rom", None, false).await.unwrap()
}

async fn undo(env: &common::Env, applied: i64) -> (u16, Value) {
    let (s, v) = env.call("POST", &format!("/api/sort/applied/{applied}/undo"), Some(json!({"dry_run": false}))).await;
    (s.as_u16(), v)
}

async fn item(env: &common::Env, topic: i64, text: &str) -> i64 {
    nier::services::items::create(&env.state, nier::db::items::NewItem { kind: "later".into(), short: text.into(), text: text.into(), topic_id: Some(topic), allow_other: true, ..Default::default() }).await.unwrap().id
}

#[tokio::test]
async fn undo_of_rename_kind_and_archive_puts_the_row_back_and_the_log_lists_them() {
    let env = common::env().await;
    let t = topic(&env, "alpha", "task").await;
    let r = apply(&env, t.id, Change::Rename("beta".into())).await;
    let k = apply(&env, t.id, Change::Kind("area".into())).await;
    let a = apply(&env, t.id, Change::Archive).await;
    assert_eq!(topic_row(&env, t.id).await["state"], "archived");
    let (s, v) = undo(&env, r.id.unwrap()).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("stands"));
    assert_eq!(undo(&env, a.id.unwrap()).await.0, 200);
    assert_eq!(undo(&env, k.id.unwrap()).await.0, 200);
    assert_eq!(undo(&env, r.id.unwrap()).await.0, 200);
    let row = topic_row(&env, t.id).await;
    assert_eq!((row["name"].as_str(), row["kind"].as_str(), row["state"].as_str()), (Some("alpha"), Some("task"), Some("active")));
    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert!(list.iter().all(|e| e["actor"] == "rom" && e["undone"].is_number()));
    assert_eq!(list[0]["action"], "archive");
}

#[tokio::test]
async fn undo_of_an_archive_brings_tmp_back_from_the_trash() {
    let env = common::env().await;
    let t = topic(&env, "alpha", "task").await;
    let tmp = nier::services::topic_files::scratch_dir(&env.state.config, t.id).join("tmp");
    write(&tmp.join("notes/n.txt"), "n");
    let a = apply(&env, t.id, Change::Archive).await;
    assert!(!tmp.join("notes").exists());
    let trash = nier::services::topic_files::scratch_dir(&env.state.config, t.id).join("trash");
    assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 1);
    let (s, v) = undo(&env, a.id.unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(std::fs::read_to_string(tmp.join("notes/n.txt")).unwrap(), "n");
    assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 0, "the emptied trash folder is removed");
    assert_eq!(topic_row(&env, t.id).await["state"], "active");
}

#[tokio::test]
async fn unarchive_is_recorded_and_undone() {
    let env = common::env().await;
    let t = topic(&env, "alpha", "task").await;
    apply(&env, t.id, Change::Archive).await;
    let u = apply(&env, t.id, Change::Unarchive).await;
    assert_eq!(topic_row(&env, t.id).await["state"], "active");
    assert_eq!(undo(&env, u.id.unwrap()).await.0, 200);
    assert_eq!(topic_row(&env, t.id).await["state"], "archived");
}

#[tokio::test]
async fn undo_dry_run_is_the_default_and_changes_nothing_and_a_second_undo_is_refused() {
    let env = common::env().await;
    let t = topic(&env, "alpha", "task").await;
    let r = apply(&env, t.id, Change::Rename("beta".into())).await;
    let id = r.id.unwrap();
    let (s, v) = env.call("POST", &format!("/api/sort/applied/{id}/undo"), None).await;
    assert_eq!(s, 200);
    assert_eq!((v["dry_run"].as_bool(), v["undone"].as_bool()), (Some(true), Some(false)));
    assert_eq!(v["changes"][0], "rename beta back to alpha");
    assert_eq!(topic_row(&env, t.id).await["name"], "beta");
    assert_eq!(undo(&env, id).await.0, 200);
    assert_eq!(undo(&env, id).await.0, 409);
    assert_eq!(undo(&env, 999).await.0, 404);
}

#[tokio::test]
async fn no_op_changes_are_not_recorded_and_bad_changes_fail() {
    let env = common::env().await;
    let t = topic(&env, "alpha", "task").await;
    let same = apply(&env, t.id, Change::Kind("task".into())).await;
    assert!((same.id, same.changed) == (None, false));
    let other = topic(&env, "taken", "task").await;
    assert!(topic_change::apply(&env.state, t.id, Change::Rename("taken".into()), "rom", None, false).await.is_err());
    assert!(topic_change::apply(&env.state, t.id, Change::ThreadOf { area: other.id, thread_name: None }, "rom", None, false).await.is_err());
    assert!(topic_change::apply(&env.state, t.id, Change::MergeInto(t.id), "rom", None, false).await.is_err());
    assert!(topic_change::apply(&env.state, t.id, Change::Kind("general".into()), "rom", None, false).await.is_err());
    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    assert!(list.as_array().unwrap().is_empty());
}

struct Merged {
    a: T,
    b: T,
    items: [i64; 2],
    applied: i64,
}

fn scratch(env: &common::Env, t: &T) -> std::path::PathBuf {
    nier::services::topic_files::scratch_dir(&env.state.config, t.id)
}

async fn merge_fixture(env: &common::Env) -> Merged {
    let a = topic(env, "alpha", "task").await;
    let b = topic(env, "beta", "task").await;
    for (t, text, ts) in [(a.thread, "a-first", 1000), (b.thread, "b-second", 2000), (a.thread, "a-third", 3000), (b.thread, "b-fourth", 4000)] {
        say(env, t, text, ts).await;
    }
    write(&b.folder.join("in/spec.pdf"), "spec");
    write(&b.folder.join("out/report.html"), "report");
    write(&scratch(env, &b).join("work/plan/plan.md"), "plan");
    write(&scratch(env, &b).join("out/video.mp4"), "video");
    write(&b.folder.join("pending/run.sh"), "echo");
    write(&b.folder.join("handoffs/handoff-1.md"), "handoff");
    write(&scratch(env, &b).join("tmp/scratch.txt"), "tmp");
    let items = [item(env, b.id, "beta item one").await, item(env, b.id, "beta item two").await];
    let out = apply(env, b.id, Change::MergeInto(a.id)).await;
    Merged { a, b, items, applied: out.id.unwrap() }
}

#[tokio::test]
async fn merge_moves_events_items_and_files_and_writes_no_by_hand_item() {
    let env = common::env().await;
    let m = merge_fixture(&env).await;
    let texts: Vec<String> = env.events(m.a.thread).await.iter().map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect();
    assert_eq!(texts, ["a-first", "b-second", "a-third", "b-fourth"]);
    assert!(env.events(m.b.thread).await.is_empty());
    let from = format!("from-{}", m.b.id);
    let dst = &m.a.folder;
    assert_eq!(std::fs::read_to_string(dst.join("in").join(&from).join("spec.pdf")).unwrap(), "spec");
    assert_eq!(std::fs::read_to_string(dst.join("out").join(&from).join("report.html")).unwrap(), "report");
    let dst_s = scratch(&env, &m.a);
    assert_eq!(std::fs::read_to_string(dst_s.join("work").join(&from).join("plan/plan.md")).unwrap(), "plan");
    assert_eq!(std::fs::read_to_string(dst_s.join("out").join(&from).join("video.mp4")).unwrap(), "video");
    assert_eq!(std::fs::read_to_string(dst.join("pending").join(&from).join("run.sh")).unwrap(), "echo");
    for d in ["in", "out", "pending"] {
        assert!(std::fs::read_dir(m.b.folder.join(d)).unwrap().next().is_none(), "{d} still holds entries");
    }
    for d in ["work", "out"] {
        assert!(std::fs::read_dir(scratch(&env, &m.b).join(d)).unwrap().next().is_none(), "scratch {d} still holds entries");
    }
    assert!(m.b.folder.join("handoffs/handoff-1.md").exists());
    let (_, items) = env.call("GET", &format!("/api/items?topic={}", m.a.id), None).await;
    let texts: Vec<&str> = items.as_array().unwrap().iter().map(|i| i["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["beta item one", "beta item two"]);
    assert!(!texts.iter().any(|t| t.contains("by hand")));
    assert_eq!(topic_row(&env, m.b.id).await["state"], "archived");
    let (_, hits) = env.call("GET", "/api/search?q=b-second", None).await;
    assert_eq!(hits[0]["thread_id"], m.a.thread);
}

#[tokio::test]
async fn undo_of_a_merge_puts_events_threads_items_and_files_back() {
    let env = common::env().await;
    let m = merge_fixture(&env).await;
    let (s, v) = env.call("POST", &format!("/api/sort/applied/{}/undo", m.applied), None).await;
    assert_eq!(s, 200);
    assert!(v["changes"].as_array().unwrap().len() >= 4);
    assert!(m.a.folder.join("in").join(format!("from-{}", m.b.id)).exists());
    let (s, v) = undo(&env, m.applied).await;
    assert_eq!(s, 200, "{v}");
    let a: Vec<String> = env.events(m.a.thread).await.iter().map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect();
    let b: Vec<String> = env.events(m.b.thread).await.iter().map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect();
    assert_eq!((a.as_slice(), b.as_slice()), (["a-first".to_string(), "a-third".to_string()].as_slice(), ["b-second".to_string(), "b-fourth".to_string()].as_slice()));
    let seqs: Vec<i64> = env.events(m.b.thread).await.iter().map(|e| e["seq"].as_i64().unwrap()).collect();
    assert_eq!(seqs, [1, 2]);
    let (_, items) = env.call("GET", &format!("/api/items?topic={}", m.b.id), None).await;
    let ids: Vec<i64> = items.as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, m.items);
    for (dir, name) in [("in", "spec.pdf"), ("out", "report.html"), ("pending", "run.sh")] {
        assert!(m.b.folder.join(dir).join(name).exists(), "{dir}/{name}");
        assert!(!m.a.folder.join(dir).join(format!("from-{}", m.b.id)).exists());
    }
    for (dir, name) in [("work", "plan/plan.md"), ("out", "video.mp4")] {
        assert!(scratch(&env, &m.b).join(dir).join(name).exists(), "scratch {dir}/{name}");
        assert!(!scratch(&env, &m.a).join(dir).join(format!("from-{}", m.b.id)).exists());
    }
    assert_eq!(topic_row(&env, m.b.id).await["state"], "active");
    assert_eq!(std::fs::read_to_string(scratch(&env, &m.b).join("tmp/scratch.txt")).unwrap(), "tmp", "tmp/ comes back from the trash");
    let (_, hits) = env.call("GET", "/api/search?q=b-second", None).await;
    assert_eq!(hits[0]["thread_id"], m.b.thread);
    assert_eq!(hits[0]["topic_id"], m.b.id);
    let (_, hits) = env.call("GET", "/api/search?q=a-third", None).await;
    assert_eq!(hits[0]["topic_id"], m.a.id);
    let threads = topic_row(&env, m.b.id).await["threads"].clone();
    assert_eq!(threads[0]["state"], "active");
}

#[tokio::test]
async fn undo_of_a_merge_is_refused_after_new_messages_in_the_target() {
    let env = common::env().await;
    let m = merge_fixture(&env).await;
    say(&env, m.a.thread, "later news", 9000).await;
    let (s, v) = undo(&env, m.applied).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().unwrap().contains("new messages"));
    assert_eq!(env.events(m.a.thread).await.len(), 5);
}

#[tokio::test]
async fn undo_is_refused_while_a_later_change_on_the_same_topic_stands() {
    let env = common::env().await;
    let m = merge_fixture(&env).await;
    let r = apply(&env, m.a.id, Change::Rename("alpha2".into())).await;
    let (s, v) = undo(&env, m.applied).await;
    assert_eq!(s, 409);
    assert!(v["error"].as_str().unwrap().contains(&format!("change {}", r.id.unwrap())));
    assert_eq!(undo(&env, r.id.unwrap()).await.0, 200);
    assert_eq!(undo(&env, m.applied).await.0, 200);
}

#[tokio::test]
async fn a_merge_whose_undo_record_cannot_be_written_puts_everything_back() {
    let env = common::env().await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    say(&env, a.thread, "a-first", 1000).await;
    say(&env, b.thread, "b-second", 2000).await;
    write(&b.folder.join("in/spec.pdf"), "spec");
    write(&scratch(&env, &b).join("work/plan.md"), "plan");
    write(&scratch(&env, &b).join("tmp/t.txt"), "t");
    let it = item(&env, b.id, "beta item").await;
    sqlx::query("CREATE TRIGGER no_record BEFORE INSERT ON sort_applied BEGIN SELECT RAISE(ABORT, 'no room'); END").execute(&env.state.pool).await.unwrap();
    assert!(topic_change::apply(&env.state, b.id, Change::MergeInto(a.id), "rom", None, false).await.is_err());
    let a_texts: Vec<String> = env.events(a.thread).await.iter().map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect();
    let b_texts: Vec<String> = env.events(b.thread).await.iter().map(|e| e["body"]["text"].as_str().unwrap().to_string()).collect();
    assert_eq!((a_texts, b_texts), (vec!["a-first".to_string()], vec!["b-second".to_string()]));
    let row = topic_row(&env, b.id).await;
    assert_eq!((row["state"].as_str(), &row["moved_to"]), (Some("active"), &Value::Null));
    assert_eq!(row["threads"][0]["state"], "active");
    let (_, items) = env.call("GET", &format!("/api/items?topic={}", b.id), None).await;
    assert_eq!(items[0]["id"], it);
    assert_eq!(std::fs::read_to_string(b.folder.join("in/spec.pdf")).unwrap(), "spec");
    assert_eq!(std::fs::read_to_string(scratch(&env, &b).join("work/plan.md")).unwrap(), "plan");
    assert_eq!(std::fs::read_to_string(scratch(&env, &b).join("tmp/t.txt")).unwrap(), "t");
    assert!(!a.folder.join("in").join(format!("from-{}", b.id)).join("spec.pdf").exists());
    let (_, hits) = env.call("GET", "/api/search?q=b-second", None).await;
    assert_eq!(hits[0]["topic_id"], b.id);
}

#[tokio::test]
async fn a_name_clash_in_the_target_aborts_the_merge_before_anything_moves() {
    let env = common::env().await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    write(&b.folder.join("in/x.txt"), "x");
    write(&b.folder.join("out/y.txt"), "y");
    write(&a.folder.join("out").join(format!("from-{}", b.id)).join("y.txt"), "taken");
    say(&env, b.thread, "keep me", 1000).await;
    let err = topic_change::apply(&env.state, b.id, Change::MergeInto(a.id), "rom", None, false).await.unwrap_err();
    assert!(matches!(err, nier::error::ServiceError::Conflict(_)));
    assert!(b.folder.join("in/x.txt").exists() && b.folder.join("out/y.txt").exists());
    assert_eq!(env.events(b.thread).await.len(), 1);
    assert_eq!(topic_row(&env, b.id).await["state"], "active");
    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    assert!(list.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn dry_run_merge_describes_the_files_and_changes_nothing() {
    let env = common::env().await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    write(&b.folder.join("in/x.txt"), "x");
    write(&b.folder.join("in/z.txt"), "z");
    say(&env, b.thread, "hello", 1000).await;
    let out = topic_change::apply(&env.state, b.id, Change::MergeInto(a.id), "rom", None, true).await.unwrap();
    assert!(out.dry_run && out.id.is_none());
    assert!(out.plan.iter().any(|l| l.contains("2 entries of in/")));
    assert!(!out.plan.iter().any(|l| l.contains("x.txt")));
    assert!(b.folder.join("in/x.txt").exists());
    assert_eq!(env.events(b.thread).await.len(), 1);
}

#[tokio::test]
async fn busy_workers_block_a_merge_even_as_a_dry_run() {
    let env = common::env().await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    env.call("POST", &format!("/api/threads/{}/messages", a.thread), Some(json!({"text": "hi"}))).await;
    env.wait_events(a.thread, 2).await;
    env.idle(a.thread).await;
    env.state.workers.get(a.thread).unwrap().status_for_tests().working = true;
    let err = topic_change::apply(&env.state, b.id, Change::MergeInto(a.id), "rom", None, true).await.unwrap_err();
    assert!(matches!(err, nier::error::ServiceError::Conflict(_)));
}

#[tokio::test]
async fn thread_of_moves_threads_items_and_files_under_an_area_and_undoes() {
    let env = common::env().await;
    let area = topic(&env, "dotfiles", "area").await;
    let b = topic(&env, "kitty", "task").await;
    say(&env, b.thread, "kitty secret", 1000).await;
    write(&scratch(&env, &b).join("work/conf.txt"), "conf");
    write(&b.folder.join("handoffs/h.md"), "h");
    let it = item(&env, b.id, "kitty item").await;
    let out = apply(&env, b.id, Change::ThreadOf { area: area.id, thread_name: None }).await;
    let view = topic_row(&env, area.id).await;
    assert_eq!(view["threads"].as_array().unwrap().len(), 2);
    assert_eq!(topic_row(&env, b.id).await["state"], "archived");
    assert_eq!(topic_row(&env, b.id).await["moved_to"], json!({"topic_id": area.id, "thread_id": b.thread}));
    assert!(scratch(&env, &area).join("work").join(format!("from-{}", b.id)).join("conf.txt").exists());
    assert!(b.folder.join("handoffs/h.md").exists());
    let (_, items) = env.call("GET", &format!("/api/items?topic={}", area.id), None).await;
    assert_eq!(items[0]["id"], it);
    let (_, hits) = env.call("GET", "/api/search?q=secret", None).await;
    assert_eq!(hits[0]["topic_id"], area.id);
    let (s, v) = undo(&env, out.id.unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(topic_row(&env, area.id).await["threads"].as_array().unwrap().len(), 1);
    assert_eq!(topic_row(&env, b.id).await["threads"].as_array().unwrap().len(), 1);
    assert_eq!(topic_row(&env, b.id).await["state"], "active");
    assert_eq!(topic_row(&env, b.id).await["moved_to"], Value::Null);
    assert!(scratch(&env, &b).join("work/conf.txt").exists());
    let (_, hits) = env.call("GET", "/api/search?q=secret", None).await;
    assert_eq!(hits[0]["topic_id"], b.id);
    let (_, items) = env.call("GET", &format!("/api/items?topic={}", b.id), None).await;
    assert_eq!(items[0]["id"], it);
}

#[tokio::test]
async fn applied_rows_keep_the_actor_and_the_summary() {
    let env = common::env().await;
    let t = topic(&env, "alpha", "task").await;
    topic_change::apply(&env.state, t.id, Change::Rename("beta".into()), "agent:phase-b", None, false).await.unwrap();
    let rows = agent_q::list_applied(&env.state.pool, 10).await.unwrap();
    assert_eq!((rows[0].actor.as_str(), rows[0].action.as_str(), rows[0].target.as_deref()), ("agent:phase-b", "rename", Some("beta")));
    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    assert_eq!((list[0]["summary"].as_str(), list[0]["topic"].as_str()), (Some("renamed to beta"), Some("beta")));
}

fn titles(view: &Value) -> Vec<String> {
    view["threads"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn thread_of_with_a_thread_name_retitles_the_moved_thread_and_undo_puts_the_old_title_back() {
    let env = common::env().await;
    let area = topic(&env, "radis", "area").await;
    let b = topic(&env, "radis-fix-login", "task").await;
    let dry = topic_change::apply(&env.state, b.id, Change::ThreadOf { area: area.id, thread_name: Some("login".into()) }, "rom", None, true).await.unwrap();
    assert!(dry.plan.iter().any(|l| l.contains("name the moved thread login instead of radis-fix-login")), "{:?}", dry.plan);
    let out = apply(&env, b.id, Change::ThreadOf { area: area.id, thread_name: Some(" login ".into()) }).await;
    assert_eq!(titles(&topic_row(&env, area.id).await), ["radis", "login"]);
    let (s, v) = undo(&env, out.id.unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["changes"].as_array().unwrap().iter().any(|c| c.as_str().unwrap().contains("radis-fix-login again")));
    assert_eq!(titles(&topic_row(&env, b.id).await), ["radis-fix-login"]);
    let c = topic(&env, "radis-other", "task").await;
    let err = topic_change::apply(&env.state, c.id, Change::ThreadOf { area: area.id, thread_name: Some("radis".into()) }, "rom", None, true).await.unwrap_err();
    assert!(matches!(err, nier::error::ServiceError::Conflict(_)));
    let err = topic_change::apply(&env.state, c.id, Change::ThreadOf { area: area.id, thread_name: Some("a/b".into()) }, "rom", None, true).await.unwrap_err();
    assert!(matches!(err, nier::error::ServiceError::BadRequest(_)));
}

#[tokio::test]
async fn the_person_renames_a_thread_dry_run_first_and_undoes_it() {
    let env = common::env().await;
    let t = topic(&env, "dotfiles", "area").await;
    let (s, v) = env.call("POST", &format!("/api/threads/{}/rename", t.thread), Some(json!({"title": "shell"}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["dry_run"].as_bool(), v["changed"].as_bool(), v["action"].as_str()), (Some(true), Some(true), Some("rename_thread")));
    assert_eq!(titles(&topic_row(&env, t.id).await), ["dotfiles"]);
    let (s, v) = env.call("POST", &format!("/api/threads/{}/rename", t.thread), Some(json!({"title": "shell", "dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(titles(&topic_row(&env, t.id).await), ["shell"]);
    let applied = v["id"].as_i64().unwrap();
    let rows = agent_q::list_applied(&env.state.pool, 10).await.unwrap();
    assert_eq!((rows[0].actor.as_str(), rows[0].action.as_str(), rows[0].target.as_deref()), ("rom", "rename_thread", Some("shell")));
    let (s, v) = env.call("POST", &format!("/api/threads/{}/rename", t.thread), Some(json!({"title": "shell", "dry_run": false}))).await;
    assert_eq!((s.as_u16(), v["changed"].as_bool()), (200, Some(false)));
    let (s, v) = undo(&env, applied).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(titles(&topic_row(&env, t.id).await), ["dotfiles"]);
    assert_eq!(env.call("POST", "/api/threads/999/rename", Some(json!({"title": "x", "dry_run": false}))).await.0, 404);
    assert_eq!(env.call("POST", &format!("/api/threads/{}/rename", t.thread), Some(json!({"title": "", "dry_run": false}))).await.0, 400);
}

#[tokio::test]
async fn a_thread_rename_refuses_a_title_taken_in_the_topic_and_its_undo_refuses_a_later_rename() {
    let env = common::env().await;
    let area = topic(&env, "dotfiles", "area").await;
    nier::services::topics::create(&env.state, "kitty", nier::services::topics::TopicKind::Area, Some(area.id)).await.unwrap();
    let err = topic_change::apply(&env.state, area.id, Change::RenameThread { thread_id: area.thread, title: "kitty".into() }, "rom", None, true).await.unwrap_err();
    assert!(matches!(err, nier::error::ServiceError::Conflict(_)));
    let first = apply(&env, area.id, Change::RenameThread { thread_id: area.thread, title: "shell".into() }).await;
    let second = apply(&env, area.id, Change::RenameThread { thread_id: area.thread, title: "zsh".into() }).await;
    let (s, v) = undo(&env, first.id.unwrap()).await;
    assert_eq!(s, 409, "{v}");
    assert_eq!(undo(&env, second.id.unwrap()).await.0, 200);
    assert_eq!(undo(&env, first.id.unwrap()).await.0, 200);
    assert_eq!(titles(&topic_row(&env, area.id).await)[0], "dotfiles");
}

async fn second_thread(env: &common::Env, area: &T, title: &str) -> i64 {
    nier::services::topics::create(&env.state, title, nier::services::topics::TopicKind::Area, Some(area.id)).await.unwrap();
    topic_row(env, area.id).await["threads"].as_array().unwrap().iter().find(|t| t["title"] == title).unwrap()["id"].as_i64().unwrap()
}

fn thread_of(view: &Value, id: i64) -> Value {
    view["threads"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone()
}

#[tokio::test]
async fn the_person_archives_a_thread_dry_run_first_unarchives_and_undoes() {
    let env = common::env().await;
    let area = topic(&env, "vertige", "area").await;
    let old = second_thread(&env, &area, "old").await;
    let path = format!("/api/threads/{old}/archive");
    let (s, v) = env.call("POST", &path, Some(json!({}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["dry_run"].as_bool(), v["changed"].as_bool(), v["action"].as_str()), (Some(true), Some(true), Some("archive_thread")));
    assert_eq!(thread_of(&topic_row(&env, area.id).await, old)["archived"], false);
    let (s, v) = env.call("POST", &path, Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    let applied = v["id"].as_i64().unwrap();
    let view = topic_row(&env, area.id).await;
    assert_eq!((thread_of(&view, old)["archived"].as_bool(), thread_of(&view, area.thread)["archived"].as_bool()), (Some(true), Some(false)));
    let rows = agent_q::list_applied(&env.state.pool, 10).await.unwrap();
    assert_eq!((rows[0].actor.as_str(), rows[0].action.as_str(), rows[0].target.as_deref()), ("rom", "archive_thread", Some("old")));
    let (s, v) = env.call("POST", &path, Some(json!({"dry_run": false}))).await;
    assert_eq!((s.as_u16(), v["changed"].as_bool()), (200, Some(false)));
    let (s, v) = undo(&env, applied).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(thread_of(&topic_row(&env, area.id).await, old)["archived"], false);
    apply(&env, area.id, Change::ArchiveThread { thread_id: old, archived: true }).await;
    let (s, v) = env.call("POST", &format!("/api/threads/{old}/unarchive"), Some(json!({"dry_run": false}))).await;
    assert_eq!((s.as_u16(), v["action"].as_str()), (200, Some("unarchive_thread")), "{v}");
    assert_eq!(thread_of(&topic_row(&env, area.id).await, old)["archived"], false);
    let (s, v) = undo(&env, v["id"].as_i64().unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(thread_of(&topic_row(&env, area.id).await, old)["archived"], true);
    assert_eq!(env.call("POST", "/api/threads/999/archive", Some(json!({"dry_run": false}))).await.0, 404);
}

#[tokio::test]
async fn a_thread_with_a_running_session_is_not_archived_and_an_idle_worker_stops_on_archive() {
    let env = common::env().await;
    let area = topic(&env, "vertige", "area").await;
    let thread = second_thread(&env, &area, "live").await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    env.idle(thread).await;
    env.state.workers.get(thread).unwrap().status_for_tests().working = true;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/archive"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 409, "{v}");
    assert!(v.to_string().contains("running session"), "{v}");
    assert_eq!(thread_of(&topic_row(&env, area.id).await, thread)["archived"], false);
    env.state.workers.get(thread).unwrap().status_for_tests().working = false;
    let (s, v) = env.call("POST", &format!("/api/threads/{thread}/archive"), Some(json!({"dry_run": false}))).await;
    assert_eq!(s, 200, "{v}");
    assert!(env.state.workers.get(thread).is_none());
    assert_eq!(thread_of(&topic_row(&env, area.id).await, thread)["archived"], true);
}

#[tokio::test]
async fn each_thread_carries_its_last_visible_activity_and_the_topic_the_latest() {
    let env = common::env().await;
    let area = topic(&env, "vertige", "area").await;
    let other = second_thread(&env, &area, "other").await;
    let quiet = second_thread(&env, &area, "quiet").await;
    say(&env, area.thread, "a", 1_000).await;
    say(&env, other, "b", 5_000).await;
    say(&env, area.thread, "c", 3_000).await;
    let view = topic_row(&env, area.id).await;
    assert_eq!(thread_of(&view, area.thread)["last_activity"], 3_000);
    assert_eq!(thread_of(&view, other)["last_activity"], 5_000);
    assert_eq!(thread_of(&view, quiet)["last_activity"], Value::Null);
    assert_eq!(view["last_activity"], 5_000);
}

fn git_ok(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").current_dir(dir).args(["-c", "user.name=t", "-c", "user.email=t@t.t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?} in {}: {}", dir.display(), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_worktree_survives_prune(repo: &Path, wt: &Path) {
    git_ok(repo, &["worktree", "prune"]);
    let list = git_ok(repo, &["worktree", "list", "--porcelain"]);
    // git spells paths with `/`, and the long name of a folder.
    let wt_path = nier::platform::dirs::slashed(&nier::platform::dirs::canonical(wt).unwrap());
    assert!(list.contains(&format!("worktree {wt_path}\n")), "{list}");
    git_ok(wt, &["status"]);
}

fn shared_clone(env: &common::Env) -> PathBuf {
    let clone = env.state.config.repos_dir.join("proj");
    std::fs::create_dir_all(&clone).unwrap();
    git_ok(&clone, &["init", "-q"]);
    git_ok(&clone, &["commit", "-q", "--allow-empty", "-m", "first"]);
    clone
}

#[tokio::test]
async fn a_worktree_of_the_shared_clone_survives_a_merge_and_its_undo() {
    let env = common::env().await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    let clone = shared_clone(&env);
    let wt = scratch(&env, &b).join("work/wt");
    std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
    git_ok(&clone, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
    let out = apply(&env, b.id, Change::MergeInto(a.id)).await;
    assert_worktree_survives_prune(&clone, &scratch(&env, &a).join("work").join(format!("from-{}", b.id)).join("wt"));
    assert!(!out.plan.iter().any(|l| l.starts_with("WARN")), "{:?}", out.plan);
    let (s, v) = undo(&env, out.id.unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert_worktree_survives_prune(&clone, &wt);
}

#[tokio::test]
async fn a_worktree_of_the_shared_clone_survives_thread_of_and_its_undo() {
    let env = common::env().await;
    let area = topic(&env, "zone", "area").await;
    let b = topic(&env, "beta", "task").await;
    let clone = shared_clone(&env);
    let wt = scratch(&env, &b).join("work/wt");
    std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
    git_ok(&clone, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
    let out = apply(&env, b.id, Change::ThreadOf { area: area.id, thread_name: None }).await;
    assert_worktree_survives_prune(&clone, &scratch(&env, &area).join("work").join(format!("from-{}", b.id)).join("wt"));
    assert!(!out.plan.iter().any(|l| l.starts_with("WARN")), "{:?}", out.plan);
    let (s, v) = undo(&env, out.id.unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert_worktree_survives_prune(&clone, &wt);
}

#[tokio::test]
async fn a_clone_kept_in_work_moves_with_its_worktree_and_both_survive_a_merge_and_its_undo() {
    let env = common::env().await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    let clone = scratch(&env, &b).join("work/own");
    std::fs::create_dir_all(&clone).unwrap();
    git_ok(&clone, &["init", "-q"]);
    git_ok(&clone, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let wt = scratch(&env, &b).join("work/wt");
    git_ok(&clone, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
    let out = apply(&env, b.id, Change::MergeInto(a.id)).await;
    let base = scratch(&env, &a).join("work").join(format!("from-{}", b.id));
    assert_worktree_survives_prune(&base.join("own"), &base.join("wt"));
    let (s, v) = undo(&env, out.id.unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert_worktree_survives_prune(&clone, &wt);
}

#[tokio::test]
async fn a_worktree_with_a_submodule_survives_a_merge_and_its_undo() {
    let env = common::env().await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    let sub = env.dir.path().join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git_ok(&sub, &["init", "-q"]);
    git_ok(&sub, &["commit", "-q", "--allow-empty", "-m", "s"]);
    let clone = shared_clone(&env);
    git_ok(&clone, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", sub.to_str().unwrap(), "sub"]);
    git_ok(&clone, &["commit", "-q", "-m", "sub"]);
    let wt = scratch(&env, &b).join("work/wt");
    std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
    git_ok(&clone, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
    git_ok(&wt, &["-c", "protocol.file.allow=always", "submodule", "update", "--init", "-q"]);
    let out = apply(&env, b.id, Change::MergeInto(a.id)).await;
    let moved = scratch(&env, &a).join("work").join(format!("from-{}", b.id)).join("wt");
    assert!(!out.plan.iter().any(|l| l.starts_with("WARN")), "{:?}", out.plan);
    git_ok(&moved, &["status"]);
    git_ok(&moved.join("sub"), &["status"]);
    assert_worktree_survives_prune(&clone, &moved);
    let (s, v) = undo(&env, out.id.unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert!(!v["changes"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().starts_with("WARN")), "{v}");
    git_ok(&wt, &["status"]);
    git_ok(&wt.join("sub"), &["status"]);
    assert_worktree_survives_prune(&clone, &wt);
}

#[tokio::test]
async fn a_worktree_whose_repository_is_gone_is_named_in_the_change_and_its_undo() {
    let env = common::env().await;
    let a = topic(&env, "alpha", "task").await;
    let b = topic(&env, "beta", "task").await;
    let wt = scratch(&env, &b).join("work/wt");
    write(&wt.join(".git"), "gitdir: /nonexistent/.git/worktrees/wt\n");
    let out = apply(&env, b.id, Change::MergeInto(a.id)).await;
    assert!(out.plan.iter().any(|l| l.starts_with("WARN worktree ") && l.contains("its repository is gone")), "{:?}", out.plan);
    let (s, v) = undo(&env, out.id.unwrap()).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["changes"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().starts_with("WARN worktree ")), "{v}");
}

#[tokio::test]
async fn the_person_turns_a_task_into_an_area_and_then_adds_a_thread() {
    let env = common::env().await;
    let t = topic(&env, "alpha", "task").await;
    let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": "beta", "kind": "area", "parent_topic": t.id}))).await;
    assert_eq!(s, 400, "{v}");
    let (s, v) = env.call("POST", &format!("/api/topics/{}/kind", t.id), Some(json!({"kind": "area"}))).await;
    assert_eq!((s.as_u16(), v["changed"].clone()), (200, json!(true)), "{v}");
    assert_eq!(topic_row(&env, t.id).await["kind"], "area");
    let (s, v) = env.call("POST", "/api/topics", Some(json!({"name": "beta", "kind": "area", "parent_topic": t.id}))).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(topic_row(&env, t.id).await["threads"].as_array().unwrap().len(), 2);
    assert_eq!(undo(&env, v_applied(&env).await).await.0, 200);
    let (s, _) = env.call("POST", &format!("/api/topics/{}/kind", t.id), Some(json!({"kind": "general"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", "/api/topics/99999/kind", Some(json!({"kind": "area"}))).await;
    assert_eq!(s, 404);
    nier::services::topics::ensure_chat(&env.state).await.unwrap();
    let chat: i64 = sqlx::query_scalar("SELECT id FROM topics WHERE kind = 'chat'").fetch_one(&env.state.pool).await.unwrap();
    let (s, v) = env.call("POST", &format!("/api/topics/{chat}/kind"), Some(json!({"kind": "area"}))).await;
    assert_eq!(s, 400, "{v}");
}

async fn v_applied(env: &common::Env) -> i64 {
    let (_, list) = env.call("GET", "/api/sort/applied", None).await;
    list[0]["id"].as_i64().unwrap()
}
