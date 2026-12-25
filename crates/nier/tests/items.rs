mod common;
use nier::db::items::NewItem;
use nier::services::items;
use serde_json::json;

async fn setup() -> (common::Env, i64, i64) {
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    (env, t["id"].as_i64().unwrap(), t["threads"][0]["id"].as_i64().unwrap())
}

async fn decision(env: &common::Env, topic: i64, thread: i64, blocking: bool, allow_other: bool) -> i64 {
    let n = NewItem {
        kind: "decision".into(),
        text: "Which db?".into(),
        short: "Which db?".into(),
        topic_id: Some(topic),
        thread_id: Some(thread),
        blocking,
        allow_other,
        choices_json: Some(json!([{"id": "sqlite", "label": "SQLite"}, {"id": "pg", "label": "Postgres"}]).to_string()),
        ..Default::default()
    };
    items::create(&env.state, n).await.unwrap().id
}

#[tokio::test]
async fn select_undo_and_outbox_then_delivered_with_next_message() {
    let (env, topic, thread) = setup().await;
    let id = decision(&env, topic, thread, false, true).await;
    let (_, list) = env.call("GET", &format!("/api/items?topic={topic}"), None).await;
    assert_eq!(list[0]["choices"][0]["id"], "sqlite");
    let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "sqlite", "note": "keep it simple"}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["state"], "selected");
    let (_, outbox) = env.call("GET", &format!("/api/topics/{topic}/outbox"), None).await;
    assert_eq!(outbox.as_array().unwrap().len(), 1);
    let (s, _) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "pg"}))).await;
    assert_eq!(s, 409);
    let (_, v) = env.call("POST", &format!("/api/items/{id}/undo"), None).await;
    assert_eq!(v["state"], "open");
    env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "pg"}))).await;
    assert!(env.engine.names().is_empty());

    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "go on"}))).await;
    let events = env.wait_events(thread, 3).await;
    let kinds: Vec<_> = events.iter().map(|e| e["kind"].as_str().unwrap()).filter(|k| *k != "assistant_text").collect();
    assert_eq!(kinds, ["results", "user_text"], "both echoes are claimed: no extra visible message");
    assert_eq!(events[1]["body"]["text"], "go on");
    assert_eq!(events[0]["body"]["text"], format!("My answers in Nier:\n- Item #{id}: Postgres\n\nThe items the person's answers refer to:\n- Item #{id} (decision): \"Which db?\"."));
    assert_eq!(events[0]["body"]["items"][0]["line"], "Which db?: pg");
    let sent = env.engine.sent("nier-1");
    assert_eq!(sent.len(), 2, "one delivery: {sent:?}");
    assert_eq!(sent[1], format!("go on\n\nMy answers in Nier:\n- Item #{id}: Postgres\n\n{}", nier::engine::from_app(&format!("The items the person's answers refer to:\n- Item #{id} (decision): \"Which db?\"."))), "the person's words first as plain lines, Nier's part after");
    let (_, list) = env.call("GET", &format!("/api/items?topic={topic}&all=true"), None).await;
    assert_eq!(list[0]["state"], "closed");
    let (s, _) = env.call("POST", &format!("/api/items/{id}/undo"), None).await;
    assert_eq!(s, 409);
}

#[tokio::test]
async fn send_now_delivers_the_outbox_alone_and_the_echo_is_not_duplicated() {
    let (env, topic, thread) = setup().await;
    let id = decision(&env, topic, thread, false, true).await;
    env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "sqlite"}))).await;
    let (s, v) = env.call("POST", &format!("/api/topics/{topic}/items/send"), None).await;
    assert_eq!((s.as_u16(), v["sent"].as_i64()), (200, Some(1)));
    let events = env.wait_events(thread, 2).await;
    let mine: Vec<_> = events.iter().map(|e| e["kind"].as_str().unwrap()).filter(|k| *k != "assistant_text").collect();
    assert_eq!(mine, ["results"], "both echoes are claimed: no extra visible message");
    let sent = env.engine.sent("nier-1");
    assert_eq!(sent.len(), 2, "one delivery: {sent:?}");
    assert_eq!(sent[1], format!("My answers in Nier:\n- Item #{id}: SQLite\n\n{}", nier::engine::from_app(&format!("The items the person's answers refer to:\n- Item #{id} (decision): \"Which db?\"."))));
    let (_, v) = env.call("POST", &format!("/api/topics/{topic}/items/send"), None).await;
    assert_eq!(v["sent"], 0);
}

#[tokio::test]
async fn blocking_results_go_at_once_and_choices_are_validated() {
    let (env, topic, thread) = setup().await;
    let strict = decision(&env, topic, thread, true, false).await;
    let (s, _) = env.call("POST", &format!("/api/items/{strict}/answer"), Some(json!({"choice": "mysql"}))).await;
    assert_eq!(s, 400);
    let (s, _) = env.call("POST", &format!("/api/items/{strict}/answer"), Some(json!({}))).await;
    assert_eq!(s, 400);
    let (_, list) = env.call("GET", &format!("/api/items?blocking=true"), None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_eq!(topics[0]["threads"][0]["live"], "blocked_on_you");
    let (s, v) = env.call("POST", &format!("/api/items/{strict}/answer"), Some(json!({"choice": "pg"}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["state"], "closed");
    let events = env.wait_events(thread, 2).await;
    assert_eq!(events[0]["kind"], "results");
    let (_, topics) = env.call("GET", "/api/topics", None).await;
    assert_ne!(topics[0]["threads"][0]["live"], "blocked_on_you");
}

#[tokio::test]
async fn pending_items_are_mirrored_and_answerable_as_items() {
    let (env, topic, thread) = setup().await;
    let v = json!({"verb": "question", "text": "Ship it?", "choices": [{"id": "y", "label": "Yes"}, {"id": "n", "label": "No"}], "allow_other": false});
    let pid = nier::services::pending::open(&env.state, thread, None, "question", &v).await.unwrap();
    let (_, list) = env.call("GET", &format!("/api/items?topic={topic}"), None).await;
    assert_eq!(list[0]["kind"], "question");
    assert_eq!(list[0]["blocking"], true);
    let id = list[0]["id"].as_i64().unwrap();
    let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "y"}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["state"], "closed");
    let (_, open) = env.call("GET", "/api/pending", None).await;
    assert!(open.as_array().unwrap().is_empty());
    let (s, _) = env.call("POST", &format!("/api/items/{id}/dismiss"), None).await;
    assert_eq!(s, 409);
    env.wait_sent("nier-1", 2).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let sent = env.engine.sent("nier-1");
    assert_eq!(sent.len(), 2, "one delivery for the answer: {sent:?}");
    let answer = format!("Answer to question #{pid}: Yes");
    assert_eq!(sent[1], format!("{answer}\n\n{}", nier::engine::from_app(&format!("Question #{pid} was: \"Ship it?\""))), "the answer line first, plain, then the labelled question text");
    assert!(nier::engine::claude_code::adapter::typed(&sent[1]), "typed, so it stays plain in the transcript");
    let events = env.wait_events(thread, 2).await;
    let user: Vec<_> = events.iter().filter(|e| e["kind"] == "user_text").collect();
    assert_eq!(user.len(), 1, "the labelled part is hidden and its echo claimed: {events:?}");
    assert_eq!(user[0]["body"]["text"], format!("Answer to question #{pid}: Yes"), "the visible message is the person's part only");
}

#[tokio::test]
async fn a_form_answered_after_its_hook_closed_is_pasted_as_numbers_and_choices_only() {
    let (env, topic, thread) = setup().await;
    let form = nier::services::pending::ask_form(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [{"question": "Pick a color?", "header": "Color", "options": [{"label": "Red"}, {"label": "Blue"}]}, {"question": "Pick a shape?", "header": "Shape", "options": [{"label": "Circle"}, {"label": "Square"}]}]}})).unwrap();
    let pid = nier::services::pending::open(&env.state, thread, None, "question", &form).await.unwrap();
    let (_, list) = env.call("GET", &format!("/api/items?topic={topic}"), None).await;
    let id = list[0]["id"].as_i64().unwrap();
    let (s, _) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"answers": {"Pick a shape?": "Square", "Pick a color?": "Blue"}}))).await;
    assert_eq!(s, 200);
    let sent = env.wait_sent("nier-1", 2).await;
    let context = nier::engine::from_app(&format!("Question #{pid} was a form:\n1. Pick a color?\n2. Pick a shape?"));
    assert_eq!(sent[1..], [format!("Answers to question #{pid}: 1: Blue; 2: Square\n\n{context}")]);
}

#[tokio::test]
async fn retrying_a_failed_answer_does_not_take_the_outbox() {
    let (env, topic, thread) = setup().await;
    let v = json!({"verb": "question", "text": "Ship it?", "choices": [{"id": "y", "label": "Yes"}], "allow_other": false});
    let pid = nier::services::pending::open(&env.state, thread, None, "question", &v).await.unwrap();
    let (_, list) = env.call("GET", &format!("/api/items?topic={topic}"), None).await;
    let id = list[0]["id"].as_i64().unwrap();
    env.engine.set_block_start(true);
    env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "y"}))).await;
    let sent_id = env.events(thread).await.iter().find(|e| e["kind"] == "user_text").unwrap()["id"].as_i64().unwrap();
    env.wait_delivery(thread, sent_id, "failed").await;
    let later = decision(&env, topic, thread, false, true).await;
    env.call("POST", &format!("/api/items/{later}/answer"), Some(json!({"choice": "pg"}))).await;
    env.engine.set_block_start(false);
    let (s, _) = env.call("POST", &format!("/api/threads/{thread}/messages/{sent_id}/retry"), None).await;
    assert_eq!(s, 200);
    env.wait_delivery(thread, sent_id, "delivered").await;
    let sent: Vec<String> = env.engine.names().iter().flat_map(|n| env.engine.sent(n)).collect();
    assert_eq!(sent[sent.len() - 1], format!("Answer to question #{pid}: Yes\n\n{}", nier::engine::from_app(&format!("Question #{pid} was: \"Ship it?\""))), "the retry sends the whole message again: {sent:?}");
    let (_, outbox) = env.call("GET", &format!("/api/topics/{topic}/outbox"), None).await;
    assert_eq!(outbox.as_array().unwrap().len(), 1, "the choice made after the answer still waits");
}

async fn selected(env: &common::Env, topic: i64, thread: i64) {
    let id = decision(env, topic, thread, false, true).await;
    env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "pg"}))).await;
}

#[tokio::test]
async fn a_send_given_up_by_its_client_leaves_the_choice_deliverable() {
    let (env, topic, thread) = setup().await;
    selected(&env, topic, thread).await;
    let send = format!("/api/topics/{topic}/items/send");
    env.engine.set_hold_start(true);
    let gone = tokio::time::timeout(std::time::Duration::from_millis(300), env.call("POST", &send, None)).await;
    assert!(gone.is_err(), "the delivery waits for the worker: {gone:?}");
    env.engine.set_hold_start(false);
    let (s, v) = env.call("POST", &send, None).await;
    assert_eq!((s.as_u16(), &v["sent"]), (200, &json!(1)), "{v}");
}

#[tokio::test]
async fn a_message_posted_while_a_choice_is_delivered_does_not_carry_it_again() {
    let (env, topic, thread) = setup().await;
    selected(&env, topic, thread).await;
    let send = format!("/api/topics/{topic}/items/send");
    env.engine.set_hold_start(true);
    let post = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let posted = env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "go on"}))).await;
        env.engine.set_hold_start(false);
        posted
    };
    let ((s, v), (posted, _)) = tokio::join!(env.call("POST", &send, None), post);
    assert_eq!((s.as_u16(), &v["sent"], posted.is_success()), (200, &json!(1), true), "{v}");
    let sent = env.wait_sent("nier-1", 3).await;
    assert_eq!(sent.iter().filter(|t| t.contains("Postgres")).count(), 1, "{sent:?}");
}

#[tokio::test]
async fn a_message_nier_composes_never_carries_the_persons_choices() {
    let (env, topic, thread) = setup().await;
    let id = decision(&env, topic, thread, false, true).await;
    env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "pg"}))).await;
    nier::services::workers::send_from_app(&env.state, thread, "from a route card").await.unwrap();
    let sent = env.wait_sent("nier-1", 2).await;
    assert_eq!(sent[1], nier::engine::from_app("from a route card"));
    let (_, outbox) = env.call("GET", &format!("/api/topics/{topic}/outbox"), None).await;
    assert_eq!(outbox.as_array().unwrap().len(), 1, "the choice waits for the person's next message or Send now");
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "go on"}))).await;
    let sent = env.wait_sent("nier-1", 3).await;
    assert!(sent[2].starts_with(&format!("go on\n\nMy answers in Nier:\n- Item #{id}: Postgres\n\n{}", nier::engine::APP_LABEL)), "{}", sent[2]);
}

#[tokio::test]
async fn the_persons_own_message_is_pasted_verbatim() {
    let (env, _topic, thread) = setup().await;
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "yes, delete the old branch"}))).await;
    let sent = env.wait_sent("nier-1", 2).await;
    assert!(sent[0].starts_with(&format!("{}\n[nier-internal] bootstrap.", nier::engine::APP_LABEL)), "{}", sent[0]);
    assert_eq!(sent[1], "yes, delete the old branch");
}

#[tokio::test]
async fn permission_item_answers_allow_or_deny() {
    let (env, _topic, thread) = setup().await;
    nier::services::pending::open(&env.state, thread, None, "permission", &json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).await.unwrap();
    let (_, list) = env.call("GET", "/api/items", None).await;
    assert_eq!(list[0]["kind"], "permission");
    assert_eq!(list[0]["cmd"], "ls");
    let id = list[0]["id"].as_i64().unwrap();
    let (s, _) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "maybe"}))).await;
    assert_eq!(s, 400);
    let (s, v) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "deny"}))).await;
    assert_eq!((s.as_u16(), v["closed"]["line"].as_str()), (200, Some("denied")));
}

#[tokio::test]
async fn closing_an_item_with_a_source_writes_no_file_and_says_done() {
    let (env, topic, _thread) = setup().await;
    let repo = env.state.config.docs_repos[0].clone();
    std::fs::create_dir_all(repo.join("topics")).unwrap();
    let page = repo.join("topics/job.md");
    let content = "---\nname: job\n---\n\n## Open\n\n- [ ] ship the thing\n";
    std::fs::write(&page, content).unwrap();
    let n = NewItem {
        kind: "later".into(),
        short: "ship the thing".into(),
        text: "ship the thing".into(),
        topic_id: Some(topic),
        allow_other: true,
        source_file: Some(page.to_string_lossy().into_owned()),
        source_line: Some(7),
        source_text: Some("- [ ] ship the thing".into()),
        ..Default::default()
    };
    let id = items::create(&env.state, n).await.unwrap().id;
    env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "done"}))).await;
    let (_, v) = env.call("POST", &format!("/api/topics/{topic}/items/send"), None).await;
    assert_eq!(v["sent"], 1);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), content);
    let (_, list) = env.call("GET", &format!("/api/items?topic={topic}&all=true"), None).await;
    assert_eq!(list[0]["closed"]["line"], "ship the thing: done");
}

#[tokio::test]
async fn allow_always_passes_the_suggestions_to_the_hook_decision() {
    use nier::services::pending;
    let env = common::env().await;
    let (_, t) = env.call("POST", "/api/topics", Some(json!({"name": "job", "kind": "task"}))).await;
    let thread = t["threads"][0]["id"].as_i64().unwrap();
    sqlx::query("INSERT INTO workers (id, thread_id, engine, tmux_name, token_hash, state, started, last_activity) VALUES (5, ?, 'fake', 'nier-5', 'h', 'warm', 1, 1)").bind(thread).execute(&env.state.pool).await.unwrap();
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "cargo test"}, "permission_suggestions": [{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "cargo test:*"}], "behavior": "allow", "destination": "session"}]});
    let state = env.state.clone();
    let held = tokio::spawn(async move { pending::hold_permission(&state, thread, 5, payload).await.unwrap() });
    let mut item = json!(null);
    for _ in 0..200 {
        let (_, list) = env.call("GET", "/api/items", None).await;
        if let Some(i) = list.as_array().and_then(|l| l.first()) {
            item = i.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let ids: Vec<_> = item["choices"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["allow", "allow_always", "deny"]);
    let (s, v) = env.call("POST", &format!("/api/items/{}/answer", item["id"]), Some(json!({"choice": "allow_always"}))).await;
    assert_eq!(s, 200);
    assert_eq!(v["closed"]["line"], "allowed always");
    let d = held.await.unwrap();
    assert!(d.allow);
    assert_eq!(d.updated_permissions[0]["rules"][0]["ruleContent"], "cargo test:*");
    let hook = nier::cli::hook::hook_output(&pending::decision_json(&d)).unwrap();
    assert_eq!(hook["hookSpecificOutput"]["decision"]["updatedPermissions"][0]["destination"], "session");
}

async fn open_permission(env: &common::Env, thread: i64, payload: serde_json::Value) -> serde_json::Value {
    nier::services::pending::open(&env.state, thread, None, "permission", &payload).await.unwrap();
    let (_, list) = env.call("GET", "/api/items", None).await;
    list.as_array().unwrap().last().unwrap().clone()
}

fn always_label(item: &serde_json::Value) -> String {
    item["choices"][1]["label"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn permission_item_exposes_the_tool_input() {
    let (env, _topic, thread) = setup().await;
    let edit = json!({"file_path": "/a/b.rs", "old_string": "x", "new_string": "y"});
    let item = open_permission(&env, thread, json!({"tool_name": "Edit", "tool_input": edit})).await;
    assert_eq!(item["tool"], json!({"name": "Edit", "input": edit}));
    let multi = json!({"file_path": "/a/b.rs", "edits": [{"old_string": "1", "new_string": "2"}]});
    let item = open_permission(&env, thread, json!({"tool_name": "MultiEdit", "tool_input": multi})).await;
    assert_eq!(item["tool"]["input"]["edits"][0]["new_string"], "2");
    let write = json!({"file_path": "/a/c.txt", "content": "hello"});
    let item = open_permission(&env, thread, json!({"tool_name": "Write", "tool_input": write})).await;
    assert_eq!(item["tool"], json!({"name": "Write", "input": write}));
}

#[tokio::test]
async fn allow_always_label_names_the_rule() {
    let (env, _topic, thread) = setup().await;
    let rule = |tool: &str, content: &str, dest: &str| json!([{"type": "addRules", "rules": [{"toolName": tool, "ruleContent": content}], "behavior": "allow", "destination": dest}]);
    let item = open_permission(&env, thread, json!({"tool_name": "WebFetch", "tool_input": {"url": "https://docs.rs/x"}, "permission_suggestions": rule("WebFetch", "domain:docs.rs", "localSettings")})).await;
    assert_eq!(always_label(&item), "Allow always for the domain docs.rs");
    let item = open_permission(&env, thread, json!({"tool_name": "Bash", "tool_input": {"command": "git status -s"}, "permission_suggestions": rule("Bash", "git status:*", "localSettings")})).await;
    assert_eq!(always_label(&item), "Allow always: Bash(git status:*)");
    let item = open_permission(&env, thread, json!({"tool_name": "Edit", "tool_input": {"file_path": "/a"}, "permission_suggestions": [{"type": "setMode", "mode": "acceptEdits", "destination": "session"}]})).await;
    assert_eq!(always_label(&item), "Allow always: edits for this session");
    let item = open_permission(&env, thread, json!({"tool_name": "Bash", "tool_input": {"command": "mkdir /tmp/x"}, "permission_suggestions": [{"type": "addDirectories", "directories": ["/tmp"], "destination": "session"}, {"type": "setMode", "mode": "acceptEdits", "destination": "session"}]})).await;
    assert_eq!(always_label(&item), "Allow always: edits in /tmp for this session");
    let item = open_permission(&env, thread, json!({"tool_name": "Bash", "tool_input": {"command": "make test"}})).await;
    assert_eq!(always_label(&item), "Allow always: Bash(make test)");
    let ids: Vec<_> = item["choices"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["allow", "allow_always", "deny"]);
}

async fn held_permission(env: &common::Env, thread: i64) -> (tokio::task::JoinHandle<nier::services::pending::Decision>, i64) {
    env.call("POST", &format!("/api/threads/{thread}/messages"), Some(json!({"text": "hi"}))).await;
    env.wait_events(thread, 2).await;
    let worker_id: i64 = sqlx::query_scalar("SELECT id FROM workers WHERE thread_id = ?").bind(thread).fetch_one(&env.state.pool).await.unwrap();
    let state = env.state.clone();
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    let held = tokio::spawn(async move { nier::services::pending::hold_permission(&state, thread, worker_id, payload).await.unwrap() });
    for _ in 0..200 {
        let (_, list) = env.call("GET", "/api/items", None).await;
        if let Some(i) = list.as_array().and_then(|l| l.first()) {
            return (held, i["id"].as_i64().unwrap());
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no permission item");
}

#[tokio::test]
async fn allow_with_a_comment_sends_it_into_the_turn() {
    let (env, _topic, thread) = setup().await;
    let (held, id) = held_permission(&env, thread).await;
    let (s, _) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "allow", "note": "fine, but use -l next time"}))).await;
    assert_eq!(s, 200);
    let d = held.await.unwrap();
    assert!(d.allow && d.message.is_none());
    let sent = env.wait_sent("nier-1", 2).await;
    assert!(sent.contains(&"Comment on the permission you just got: fine, but use -l next time".to_string()), "{sent:?}");
}

#[tokio::test]
async fn deny_with_a_comment_denies_with_that_text_and_sends_no_message() {
    let (env, _topic, thread) = setup().await;
    let (held, id) = held_permission(&env, thread).await;
    let (s, _) = env.call("POST", &format!("/api/items/{id}/answer"), Some(json!({"choice": "deny", "note": "not in this folder"}))).await;
    assert_eq!(s, 200);
    let d = held.await.unwrap();
    assert!(!d.allow);
    assert_eq!(d.message.as_deref(), Some("not in this folder"));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(env.engine.sent("nier-1").iter().all(|t| !t.contains("Comment on the permission")));
}
