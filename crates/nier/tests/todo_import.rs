mod common;
use nier::db::items::NewItem;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

struct Rig {
    env: common::Env,
    docs: PathBuf,
}

async fn rig(owner: &str) -> Rig {
    let owner = owner.to_string();
    let env = common::env_with(move |c| c.todo_owner = owner).await;
    let docs = env.state.config.docs_repos[0].clone();
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/docs"), &docs);
    Rig { env, docs }
}

impl Rig {
    async fn topic(&self, name: &str) -> i64 {
        let (_, t) = self.env.call("POST", "/api/topics", Some(json!({"name": name, "kind": "task"}))).await;
        t["id"].as_i64().unwrap()
    }

    async fn import(&self, dry_run: bool, map: Value) -> (u16, Value) {
        let (s, v) = self.env.call("POST", "/api/todo/import", Some(json!({"dry_run": dry_run, "map": map}))).await;
        (s.as_u16(), v)
    }

    async fn items(&self, topic: i64) -> Vec<Value> {
        let (_, v) = self.env.call("GET", &format!("/api/items?topic={topic}&all=true"), None).await;
        v.as_array().unwrap().clone()
    }

    async fn topic_named(&self, name: &str) -> Option<nier::db::topics::TopicRow> {
        nier::db::topics::get_topic_by_name(&self.env.state.pool, name).await.unwrap()
    }

    async fn base(&self) -> (i64, i64, i64) {
        let alpha = self.topic("alpha").await;
        nier::db::topics::insert_folder(&self.env.state.pool, alpha, "/legacy/issues/alpha", "legacy", Some(1)).await.unwrap();
        (alpha, self.topic("beta").await, self.topic("nas").await)
    }

    fn docs_name(&self) -> String {
        self.docs.file_name().unwrap().to_string_lossy().into_owned()
    }
}

fn line<'a>(v: &'a Value, text: &str) -> &'a Value {
    v["lines"].as_array().unwrap().iter().find(|l| l["text"] == text).unwrap_or_else(|| panic!("no line {text}"))
}

fn line_no(path: &Path, needle: &str) -> usize {
    std::fs::read_to_string(path).unwrap().lines().position(|l| l == needle).unwrap() + 1
}

#[tokio::test]
async fn uc_todo_1_pages_map_by_folder_then_by_name_and_a_dry_run_writes_nothing() {
    let r = rig("rom").await;
    let (alpha, beta, nas) = r.base().await;
    let (s, v) = r.import(true, json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["dry_run"], true);
    assert_eq!(line(&v, "alpha first item that continues here")["target"]["topic_id"], alpha);
    assert_eq!(line(&v, "alpha first item that continues here")["kind"], "later");
    assert_eq!(line(&v, "alpha check item")["kind"], "check");
    assert_eq!(line(&v, "beta item")["target"]["topic_id"], beta);
    assert_eq!(line(&v, "ownerless item")["target"]["topic_id"], beta);
    assert_eq!(line(&v, "nas machine item")["target"]["topic_id"], nas);
    assert_eq!(line(&v, "alpha first item that continues here")["file"], format!("{}/topics/alpha.md", r.docs_name()));
    assert!(v["lines"].as_array().unwrap().iter().all(|l| !l["text"].as_str().unwrap().contains("generated copy") && !l["text"].as_str().unwrap().contains("finished") && !l["text"].as_str().unwrap().contains("wrong block")));
    assert_eq!((v["added"].as_i64(), v["adopted"].as_i64(), v["created_topics"].as_i64(), v["skipped_other_owner"].as_i64()), (Some(12), Some(0), Some(4), Some(3)));
    for t in [alpha, beta, nas] {
        assert!(r.items(t).await.is_empty());
    }
    assert!(r.topic_named("newarea").await.is_none() && r.topic_named("General").await.is_none());
}

#[tokio::test]
async fn uc_todo_2_a_page_without_a_topic_creates_an_area_with_state_and_doc_page() {
    let r = rig("rom").await;
    r.base().await;
    let (_, v) = r.import(false, json!({})).await;
    assert_eq!(v["added"], 12);
    let new = r.topic_named("newarea").await.unwrap();
    assert_eq!((new.kind.as_str(), new.state.as_str()), ("area", "paused"));
    assert_eq!(new.doc_page.as_deref(), Some(format!("{}/topics/newarea/index.md", r.docs_name()).as_str()));
    let items = r.items(new.id).await;
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|i| i["kind"] == "later" && i["state"] == "open"));
    let host = r.topic_named("newhost").await.unwrap();
    assert_eq!((host.kind.as_str(), host.state.as_str()), ("area", "active"));
    assert_eq!(host.doc_page.as_deref(), Some(format!("{}/machines/newhost.md", r.docs_name()).as_str()));
    let item = &r.items(new.id).await[0];
    assert_eq!(item["source"]["line"], line_no(&r.docs.join("topics/newarea/index.md"), "- [ ] newarea item one"));
}

#[tokio::test]
async fn uc_todo_3_hand_lines_go_to_their_section_topic_general_or_the_map_choice() {
    let r = rig("rom").await;
    let (_, beta, _) = r.base().await;
    let unfiled = r.topic("_unfiled").await;
    let todo = format!("{}/TODO.md", r.docs_name());
    let loose = line_no(&r.docs.join("TODO.md"), "- [ ] loose line with no subject");
    let (_, dry) = r.import(true, json!({})).await;
    assert_eq!(line(&dry, "loose line with no subject")["target"]["general"], true);
    assert_eq!(line(&dry, "rotate the vault key second part of the line")["target"]["new_topic"], "Passwords");
    assert_eq!(line(&dry, "hand line under a topic section")["target"]["topic_id"], beta);
    let work = line(&dry, "work: file the expense report");
    assert_eq!((work["skipped"].as_str(), work["action"].as_str()), (Some("other_owner"), Some("skip")));

    let (s, _) = r.import(false, json!({format!("{todo}:{loose}"): "nope"})).await;
    assert_eq!(s, 400);
    assert!(r.topic_named("Passwords").await.is_none());

    let (_, v) = r.import(false, json!({})).await;
    assert_eq!(v["skipped_other_owner"], 3);
    let general = r.topic_named("General").await.unwrap();
    assert_eq!((general.id, general.kind.as_str()), (unfiled, "general"));
    assert!(r.topic_named("_unfiled").await.is_none());
    assert_eq!(r.items(general.id).await.len(), 1);
    let pw = r.topic_named("Passwords").await.unwrap();
    assert_eq!((pw.kind.as_str(), pw.state.as_str(), pw.doc_page), ("area", "paused", None));
    let pw_items = r.items(pw.id).await;
    assert_eq!(pw_items.len(), 1);
    assert_eq!(pw_items[0]["text"], "rotate the vault key second part of the line");
    assert!(r.items(beta).await.iter().any(|i| i["text"] == "hand line under a topic section"));
    assert!(!r.items(pw.id).await.iter().any(|i| i["text"].as_str().unwrap().contains("expense")));
}

#[tokio::test]
async fn the_map_overrides_a_target_skips_a_line_and_rejects_bad_input() {
    let r = rig("rom").await;
    let (alpha, beta, _) = r.base().await;
    let loose = line_no(&r.docs.join("TODO.md"), "- [ ] loose line with no subject");
    let beta_line = line_no(&r.docs.join("topics/beta.md"), "- [ ] beta item");
    let owner_line = line_no(&r.docs.join("topics/noowner.md"), "- [ ] ownerless item");
    let new_line = line_no(&r.docs.join("topics/newarea/index.md"), "- [ ] newarea item one");
    let name = r.docs_name();
    let key = |f: &str, n: usize| format!("{name}/{f}:{n}");
    let map = json!({
        key("TODO.md", loose): alpha.to_string(),
        key("topics/beta.md", beta_line): "skip",
        key("topics/noowner.md", owner_line): "general",
        key("topics/newarea/index.md", new_line): "new:Brand New",
    });
    let (_, dry) = r.import(true, map.clone()).await;
    assert_eq!(line(&dry, "loose line with no subject")["target"]["topic_id"], alpha);
    assert_eq!(line(&dry, "beta item")["skipped"], "map");
    assert_eq!(line(&dry, "ownerless item")["target"]["general"], true);
    assert_eq!(line(&dry, "newarea item one")["target"]["new_topic"], "Brand New");
    assert_eq!(dry["skipped_other_owner"], 3);
    let (s, _) = r.import(false, map).await;
    assert_eq!(s, 200);
    assert!(r.topic_named("Brand New").await.is_some());
    assert!(r.items(alpha).await.iter().any(|i| i["text"] == "loose line with no subject"));
    assert!(!r.items(beta).await.iter().any(|i| i["text"] == "beta item"));

    for bad in [json!({"nolinesuffix": "skip"}), json!({key("TODO.md", 9999): "skip"}), json!({key("TODO.md", loose): "424242"}), json!({key("TODO.md", loose): "no such topic"}), json!({key("TODO.md", loose): "new:a/b"})] {
        let (s, v) = r.import(true, bad.clone()).await;
        assert_eq!(s, 400, "{bad} {v}");
    }
}

#[tokio::test]
async fn uc_todo_4_a_second_import_adds_nothing_and_closed_items_stay_closed() {
    let r = rig("rom").await;
    let (alpha, _, _) = r.base().await;
    let (_, first) = r.import(false, json!({})).await;
    assert_eq!(first["added"], 12);
    let (_, again) = r.import(false, json!({})).await;
    assert_eq!((again["added"].as_i64(), again["adopted"].as_i64(), again["created_topics"].as_i64()), (Some(0), Some(0), Some(0)));
    assert!(again["lines"].as_array().unwrap().iter().filter(|l| l["skipped"].is_null()).all(|l| l["action"] == "present"));
    let items = r.items(alpha).await;
    assert_eq!(items.len(), 3);
    let id = items[0]["id"].as_i64().unwrap();
    r.env.call("POST", &format!("/api/items/{id}/dismiss"), None).await;
    let (_, third) = r.import(false, json!({})).await;
    assert_eq!(third["added"], 0);
    assert_eq!(r.items(alpha).await.len(), 3);
}

#[tokio::test]
async fn uc_todo_4_mirrored_items_are_adopted_and_get_their_topic() {
    let r = rig("rom").await;
    let (alpha, _, _) = r.base().await;
    let file = r.docs.join("topics").join("alpha.md").to_string_lossy().into_owned();
    let mirrored = |raw: &str, text: &str| NewItem {
        kind: "later".into(),
        short: text.into(),
        text: text.into(),
        allow_other: true,
        source_file: Some(file.clone()),
        source_line: Some(1),
        source_text: Some(raw.into()),
        ..Default::default()
    };
    let orphan = nier::services::items::create(&r.env.state, mirrored("- [ ] alpha second item", "alpha second item")).await.unwrap();
    assert_eq!(orphan.topic_id, 0);
    let (_, dry) = r.import(true, json!({})).await;
    assert_eq!((dry["adopted"].as_i64(), dry["added"].as_i64()), (Some(1), Some(11)));
    assert_eq!(line(&dry, "alpha second item")["action"], "adopt");
    let (_, v) = r.import(false, json!({})).await;
    assert_eq!((v["adopted"].as_i64(), v["added"].as_i64()), (Some(1), Some(11)));
    let items = r.items(alpha).await;
    assert_eq!(items.len(), 3);
    assert!(items.iter().any(|i| i["id"] == orphan.id && i["topic_id"] == alpha));
    let (_, again) = r.import(false, json!({})).await;
    assert_eq!((again["adopted"].as_i64(), again["added"].as_i64()), (Some(0), Some(0)));
}

#[tokio::test]
async fn uc_todo_5_closing_an_imported_item_writes_nothing_to_any_file() {
    let r = rig("rom").await;
    let (alpha, _, _) = r.base().await;
    r.import(false, json!({})).await;
    let snapshot = |dir: &Path| -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(base, &p, out);
                } else {
                    out.push((p.strip_prefix(base).unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()));
                }
            }
        }
        walk(dir, dir, &mut out);
        out.sort();
        out
    };
    let docs_before = snapshot(&r.docs);
    let item = r.items(alpha).await[0].clone();
    let id = item["id"].as_i64().unwrap();
    let (s, _) = r.env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "done"}))).await;
    assert_eq!(s, 200);
    let (_, v) = r.env.call("POST", &format!("/api/topics/{alpha}/items/send"), None).await;
    assert_eq!(v["sent"], 1);
    assert_eq!(snapshot(&r.docs), docs_before);
    let closed = r.items(alpha).await.into_iter().find(|i| i["id"] == id).unwrap();
    assert_eq!(closed["state"], "closed");
    assert!(!closed["closed"]["line"].as_str().unwrap().contains("ticked") && !closed["closed"]["line"].as_str().unwrap().contains("page"));
}

#[tokio::test]
async fn work_owner_imports_only_work_pages_and_work_hand_lines() {
    let r = rig("work").await;
    let (alpha, beta, nas) = r.base().await;
    let (_, v) = r.import(true, json!({})).await;
    assert_eq!((v["added"].as_i64(), v["skipped_other_owner"].as_i64(), v["created_topics"].as_i64()), (Some(3), Some(12), Some(2)));
    assert_eq!(line(&v, "work page item")["target"]["new_topic"], "jobwork");
    let hand = line(&v, "file the expense report");
    assert_eq!((hand["action"].as_str(), hand["target"]["new_topic"].as_str()), (Some("add"), Some("Passwords")));
    assert_eq!(line(&v, "beta item")["skipped"], "other_owner");
    assert_eq!(line(&v, "alpha check item")["skipped"], "other_owner");
    r.import(false, json!({})).await;
    for t in [alpha, beta, nas] {
        assert!(r.items(t).await.is_empty());
    }
    let job = r.topic_named("jobwork").await.unwrap();
    let kinds: Vec<_> = r.items(job.id).await.iter().map(|i| i["kind"].as_str().unwrap().to_string()).collect();
    assert_eq!(kinds, vec!["later", "check"]);
    let pw = r.topic_named("Passwords").await.unwrap();
    let pw_items = r.items(pw.id).await;
    assert_eq!(pw_items.len(), 1);
    assert_eq!(pw_items[0]["text"], "file the expense report");
    assert!(r.topic_named("General").await.is_none());
    let (_, again) = r.import(false, json!({})).await;
    assert_eq!(again["added"], 0);
}

#[tokio::test]
async fn import_defaults_to_a_dry_run_without_a_body() {
    let r = rig("rom").await;
    r.base().await;
    let (s, v) = r.env.call("POST", "/api/todo/import", None).await;
    assert_eq!(s, 200);
    assert_eq!(v["dry_run"], true);
    assert!(r.topic_named("newarea").await.is_none());
    let (s, _) = r.env.call("POST", "/api/todo/sync", None).await;
    assert_eq!(s, 404);
}
