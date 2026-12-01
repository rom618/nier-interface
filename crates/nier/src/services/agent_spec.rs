use serde_json::{Value, json};
use std::collections::BTreeSet;
use utoipa::OpenApi;

const TAG: &str = "agent";

pub struct Note {
    pub method: &'static str,
    pub path: &'static str,
    pub what: &'static str,
    pub when: &'static str,
    pub destructive: bool,
    pub example: fn() -> Value,
}

fn topic_example() -> Value {
    json!({"id": 12, "name": "dotfiles", "kind": "area", "state": "active", "updated": 1764592000000i64, "open_items": 2, "threads": [{"id": 12, "title": "dotfiles", "state": "active"}]})
}

fn change_example() -> Value {
    json!({"id": null, "dry_run": true, "changed": true, "action": "rename", "topic_id": 12, "summary": "renamed to dots", "plan": ["rename dotfiles to dots", "the folder keeps its path"], "hint": "nothing changed yet; send dry_run false to apply"})
}

fn item_example() -> Value {
    json!({"changed": true, "item": {"id": 40, "kind": "later", "short": "check the backup", "text": "check the backup", "topic_id": 12, "state": "open", "blocking": false, "created": 1764592000000i64, "closed_line": null}})
}

pub const NOTES: &[Note] = &[
    Note { method: "get", path: "/api/agent", what: "this spec: routes, inputs, errors, workflows", when: "first call of every session, before any other route", destructive: false, example: || json!({"openapi": "3.1.0", "paths": {}, "x-workflows": []}) },
    Note { method: "get", path: "/api/agent/topics", what: "list topics with kind, state, threads and open item counts", when: "to find a topic or see what exists; filter by q (name part) or state", destructive: false, example: || json!([topic_example()]) },
    Note { method: "post", path: "/api/agent/topics", what: "create a topic of kind area or task; an existing name answers changed false", when: "a new subject has no topic yet", destructive: false, example: || json!({"changed": true, "topic": topic_example()}) },
    Note { method: "get", path: "/api/agent/topics/{reference}", what: "one topic: threads, open item count, last line", when: "before changing a topic, to read what it is", destructive: false, example: topic_example },
    Note { method: "post", path: "/api/agent/topics/{reference}/rename", what: "rename a topic; its folder keeps its path", when: "the name is misleading", destructive: true, example: change_example },
    Note { method: "post", path: "/api/agent/topics/{reference}/archive", what: "archive a topic: stops its workers, keeps files and history searchable", when: "the work is finished and not needed again", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "archive", "topic_id": 12, "summary": "archived", "plan": ["archive the topic, stop its workers, release its slot"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { method: "post", path: "/api/agent/topics/{reference}/merge", what: "merge the conversation, items and in/out/pending files plus the scratch work and out files of a topic into another (files go under from-<id>/), then archive it", when: "two topics are the same work", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "merge_into", "topic_id": 13, "summary": "conversation merged into dotfiles", "plan": ["merge 40 event(s) of dots-old and dotfiles by time into thread 12", "move 1 item(s) to dotfiles", "archive the source topic"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { method: "post", path: "/api/agent/topics/{reference}/move", what: "move a topic's threads, items and files under an area topic, then archive the source", when: "a topic is a piece of work inside an area", destructive: true, example: change_example },
    Note { method: "post", path: "/api/agent/topics/{reference}/info", what: "set goal (one line, 300 chars), notes (markdown, 20 KB) and doc_page (<repo>/topics/...md); an empty string clears a field", when: "a topic needs its goal, its docs page or its notes written", destructive: false, example: || json!({"changed": true, "topic": topic_example()}) },
    Note { method: "get", path: "/api/agent/topics/{reference}/folder", what: "list files of the topic's in/ or out/ folder, newest first (no paths outside those two)", when: "to see what rom gave (in) or what was delivered (out)", destructive: false, example: || json!([{"path": "report.html", "size": 1200, "mtime": 1764592000000i64, "dir": "out"}]) },
    Note { method: "get", path: "/api/agent/topics/{reference}/folder/raw", what: "bytes of one file under in/ or out/, type by extension", when: "to read a file listed by the folder route", destructive: false, example: || json!("file bytes, not JSON") },
    Note { method: "get", path: "/api/agent/threads/{id}/events", what: "visible messages of a thread in id order after a cursor", when: "to read a conversation page by page: pass the last id as after", destructive: false, example: || json!([{"id": 5, "thread_id": 12, "seq": 3, "ts": 1764592000000i64, "kind": "user_text", "role": "user", "body": {"text": "hello"}}]) },
    Note { method: "get", path: "/api/agent/transcripts", what: "terminal and Nier sessions the inventory knows, filter by topic, state or group (start cwd)", when: "to see unsorted sessions before attaching or culling them", destructive: false, example: || json!([{"id": 3, "engine": "claude-code", "session_id": "abc", "origin": "terminal", "state": "unsorted", "cull_reason": null, "topic_id": null, "thread_id": null, "start_cwd": "/home/u/proj", "started": 1764592000000i64, "ended": null, "title": null, "user_msgs": 4, "bytes": 20000, "first_user": ["fix the build"]}]) },
    Note { method: "post", path: "/api/agent/transcripts/scan", what: "discover session files, classify, auto-cull and import linked ones; the dry run reports without writing", when: "before sorting sessions, to refresh the inventory", destructive: true, example: || json!({"dry_run": true, "found": 40, "linked": 30, "imported_events": 0, "culled": {"empty": 2, "aborted": 1, "internal": 3}, "redacted_events": 1, "job": 0, "unsorted_groups": 4}) },
    Note { method: "post", path: "/api/agent/transcripts/{id}/attach", what: "link a terminal session (and its subagents) to a topic and import its events; recorded for undo", when: "an unsorted session belongs to a topic", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "transcript_ids": [3], "action": "attach_session", "summary": "attached 1 session(s) to dotfiles", "plan": ["link 1 session(s) (and their subagents) to the first thread of dotfiles", "import their events once the files are 10 minutes old"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { method: "post", path: "/api/agent/transcripts/{id}/cull", what: "mark a session culled with a reason and delete its imported events; recorded for undo", when: "a session is throwaway work tied to no subject", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "transcript_ids": [3], "action": "cull_session", "summary": "culled session 3: quick question", "plan": ["mark 1 transcript row(s) culled and delete their imported events"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { method: "post", path: "/api/agent/transcripts/groups/attach", what: "attach every unsorted session whose start cwd or sort group key equals group to a topic, as one undoable change", when: "a whole folder's sessions belong to one topic", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "transcript_ids": [3, 4], "action": "attach_session", "summary": "attached 2 session(s) to dotfiles", "plan": [], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { method: "post", path: "/api/agent/todo/import", what: "import open and check lines of the docs repos (topics, machines, hand-written TODO) as Nier items; map overrides a line's target ('<file>:<line>': topic id, name, new:<name>, general or skip); idempotent", when: "once, to move TODO lines into Nier, or to re-run after docs changed", destructive: true, example: || json!({"dry_run": true, "lines": [], "created_topics": 1, "added": 12, "adopted": 3, "skipped_other_owner": 2}) },
    Note { method: "get", path: "/api/agent/items", what: "list items (open by default); global when no topic is given", when: "to see what is open for rom or for a topic", destructive: false, example: || json!([item_example()["item"].clone()]) },
    Note { method: "post", path: "/api/agent/items", what: "add a later or check item to a topic; the same open text answers changed false", when: "something is left for rom to do or to check", destructive: false, example: item_example },
    Note { method: "post", path: "/api/agent/items/{id}/close", what: "close a later or check item with a note", when: "the item is done", destructive: false, example: item_example },
    Note { method: "post", path: "/api/agent/items/{id}/reopen", what: "reopen a closed later or check item", when: "an item was closed by mistake", destructive: false, example: item_example },
    Note { method: "get", path: "/api/agent/sort/runs", what: "recent sort runs", when: "to wait for a run to finish", destructive: false, example: || json!([{"id": 3, "topic_id": 70, "state": "running", "folders": 70, "created": 1764592000000i64, "finished": null, "kind": "full"}]) },
    Note { method: "get", path: "/api/agent/sort/proposals", what: "sort proposals, filter by state (pending, accepted, refused) or run", when: "to review what a sort run proposed", destructive: false, example: || json!([{"id": 9, "run_id": 3, "topic_id": 5, "action": "thread_of", "target": "dotfiles", "reason": "belongs to dotfiles", "state": "pending", "created": 1764592000000i64, "topic": "kitty"}]) },
    Note { method: "post", path: "/api/agent/sort/propose", what: "start a sort run over all topics (one model worker); the dry run answers the input count", when: "topics are unsorted and rom wants a sort", destructive: true, example: || json!({"dry_run": true, "inputs": 70, "hint": "nothing started; send dry_run false to start a sort run over these topics"}) },
    Note { method: "post", path: "/api/agent/sort/sessions/propose", what: "start a sort run over the groups of unsorted sessions (git top-level, home, scratch or the start folder; one model worker); the dry run answers the group count", when: "unsorted sessions exist after a scan and rom wants them placed", destructive: true, example: || json!({"dry_run": true, "inputs": 4, "hint": "nothing started; send dry_run false to start a sort run over these session groups"}) },
    Note { method: "post", path: "/api/agent/sort/accept-all", what: "apply every pending proposal (of one run when run_id is given), each recorded for undo; a failing one is reported and the rest go on", when: "after reading the dry run list and finding every line right", destructive: true, example: || json!([{"proposal_id": 9, "action": "attach_session", "target": "dotfiles", "result": "would apply: attached 3 session(s) to dotfiles"}]) },
    Note { method: "post", path: "/api/agent/sort/proposals/{id}/accept", what: "apply a pending proposal, optionally with an edited action or target; recorded for undo", when: "after reading the topic, when the proposal is right or fixable by an edit", destructive: true, example: || json!({"dry_run": true, "proposal_id": 9, "state": "pending", "change": change_example()}) },
    Note { method: "post", path: "/api/agent/sort/proposals/{id}/refuse", what: "refuse a pending proposal with a reason", when: "the proposal is wrong", destructive: false, example: || json!({"id": 9, "run_id": 3, "topic_id": 5, "action": "archive", "target": null, "reason": "done for 60 days", "state": "refused", "created": 1764592000000i64, "topic": "kitty"}) },
    Note { method: "get", path: "/api/agent/sort/applied", what: "changes applied by sort or by agents, newest first, with who did them and whether undone", when: "to find the id to undo, or to report what was changed", destructive: false, example: || json!([{"id": 4, "proposal_id": 9, "action": "rename", "topic_id": 12, "topic": "dots", "target": "dots", "actor": "agent:phase-b", "applied": 1764592000000i64, "undone": null, "summary": "renamed to dots"}]) },
    Note { method: "post", path: "/api/agent/undo/{id}", what: "undo an applied change: names, kinds, archive state, threads, items, events and moved files go back", when: "a change was wrong; refused (409) while a later change on the same topic stands", destructive: true, example: || json!({"applied_id": 4, "dry_run": true, "undone": false, "changes": ["rename dots back to dotfiles"], "hint": "nothing changed yet; send dry_run false to undo"}) },
    Note { method: "get", path: "/api/agent/writes", what: "the log of agent writes (time, key, route, status, summary)", when: "to report what agents did", destructive: false, example: || json!([{"id": 1, "ts": 1764592000000i64, "key_name": "phase-b", "route": "POST /api/agent/topics/{reference}/rename", "status": 200, "summary": "rename dotfiles (12): renamed to dots", "applied_id": 4}]) },
];

pub fn workflows() -> Value {
    json!([
        {"name": "auto-sort", "steps": [
            "GET /api/agent/sort/proposals?state=pending",
            "for each: GET /api/agent/topics/{topic_id} and read it; never accept on the proposal text alone",
            "POST /api/agent/sort/proposals/{id}/accept with dry_run true (add action or target to edit); show the plan",
            "same call with dry_run false, or POST .../refuse with a reason",
            "finish with one POST /api/agent/items kind later in the General topic: 'Auto-sort applied N changes (ids ...); undo in Sort > Applied'"]},
        {"name": "todo-import", "steps": [
            "POST /api/agent/todo/import with dry_run true; read every line and its target",
            "fix wrong or unknown targets with map {'<file>:<line>': topic id | name | new:<name> | general | skip} and repeat the dry run until it is right",
            "same call with dry_run false",
            "verify: the added plus adopted counts match the dry run, and GET /api/agent/items?topic= shows them"]},
        {"name": "undo", "steps": [
            "GET /api/agent/sort/applied to find the id (undone is null)",
            "POST /api/agent/undo/{id} with dry_run true and show the changes",
            "same call with dry_run false; on 409 undo the later change first or stop"]},
        {"name": "session-sort", "steps": [
            "POST /api/agent/transcripts/scan with dry_run true, then dry_run false",
            "POST /api/agent/sort/sessions/propose with dry_run true (the group count), then dry_run false",
            "poll GET /api/agent/sort/runs until the run is done",
            "continue with auto-sort: proposals with a group_key read GET /api/agent/transcripts?state=unsorted&group=<group_key>; attach_session needs an existing topic, new_topic creates one, cull is for one-off throwaway work"]},
        {"name": "sort-run", "steps": [
            "POST /api/agent/sort/propose with dry_run true (the input count), then dry_run false",
            "poll GET /api/agent/sort/runs until the run is done",
            "continue with auto-sort"]}
    ])
}

fn note_for(method: &str, path: &str) -> Option<&'static Note> {
    NOTES.iter().find(|n| n.method == method && n.path == path)
}

fn collect_refs(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, val) in m {
                if k == "$ref"
                    && let Some(name) = val.as_str().and_then(|s| s.strip_prefix("#/components/schemas/"))
                {
                    out.insert(name.to_string());
                }
                collect_refs(val, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect_refs(x, out)),
        _ => {}
    }
}

fn fill_any(v: &mut Value) {
    if let Some(props) = v.get_mut("properties").and_then(Value::as_object_mut) {
        for p in props.values_mut() {
            if p.as_object().is_some_and(|m| m.is_empty()) {
                *p = json!({"type": "object", "description": "any JSON value"});
            } else {
                fill_any(p);
            }
        }
    }
    if let Some(items) = v.get_mut("items") {
        fill_any(items);
    }
}

pub fn agent_operations(doc: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(paths) = doc.get("paths").and_then(Value::as_object) {
        for (path, ops) in paths {
            for (method, op) in ops.as_object().into_iter().flatten() {
                let tagged = op.get("tags").and_then(Value::as_array).is_some_and(|t| t.iter().any(|x| x == TAG));
                if tagged {
                    out.push((method.clone(), path.clone()));
                }
            }
        }
    }
    out
}

pub fn filter(doc: &Value) -> Value {
    let mut paths = serde_json::Map::new();
    for (method, path) in agent_operations(doc) {
        let mut op = doc["paths"][&path][&method].clone();
        if let Some(note) = note_for(&method, &path) {
            let mut x = json!({"what": note.what, "when": note.when, "destructive": note.destructive, "example": (note.example)()});
            if note.destructive {
                x["dry_run"] = json!("default true; send false to apply");
            }
            op["x-agent"] = x;
        }
        paths.entry(path).or_insert_with(|| json!({}))[method] = op;
    }
    let mut wanted = BTreeSet::new();
    collect_refs(&Value::Object(paths.clone()), &mut wanted);
    let all = doc["components"]["schemas"].as_object().cloned().unwrap_or_default();
    loop {
        let before = wanted.len();
        let mut more = BTreeSet::new();
        for name in &wanted {
            if let Some(s) = all.get(name) {
                collect_refs(s, &mut more);
            }
        }
        wanted.extend(more);
        if wanted.len() == before {
            break;
        }
    }
    let mut schemas: serde_json::Map<String, Value> = all.into_iter().filter(|(k, _)| wanted.contains(k)).collect();
    schemas.values_mut().for_each(fill_any);
    json!({
        "openapi": doc["openapi"],
        "info": {"title": "nier agent API", "version": doc["info"]["version"], "description": "Routes for agents, authorised by Authorization: Bearer <key>. Destructive routes default to dry_run true. Read x-agent on each operation."},
        "paths": paths,
        "components": {"schemas": schemas},
        "x-workflows": workflows(),
    })
}

pub fn spec_value() -> Value {
    let doc = serde_json::to_value(crate::ApiDoc::openapi()).expect("openapi json");
    filter(&doc)
}

pub fn spec_yaml() -> String {
    let api: utoipa::openapi::OpenApi = serde_json::from_value(spec_value()).expect("agent spec parses as openapi");
    api.to_yaml().expect("agent spec yaml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_agent_operation_has_a_note_and_every_note_an_operation() {
        let doc = serde_json::to_value(crate::ApiDoc::openapi()).unwrap();
        let ops: BTreeSet<(String, String)> = agent_operations(&doc).into_iter().collect();
        let notes: BTreeSet<(String, String)> = NOTES.iter().map(|n| (n.method.to_string(), n.path.to_string())).collect();
        assert_eq!(ops, notes);
    }

    #[test]
    fn spec_holds_only_agent_paths_and_the_workflows() {
        let spec = spec_value();
        for path in spec["paths"].as_object().unwrap().keys() {
            assert!(path.starts_with("/api/agent"), "{path}");
        }
        assert!(spec["x-workflows"].as_array().unwrap().iter().any(|w| w["name"] == "auto-sort"));
        assert!(spec["paths"]["/api/agent/undo/{id}"]["post"]["x-agent"]["destructive"].as_bool().unwrap());
    }

    #[test]
    fn schemas_are_pruned_to_the_referenced_ones() {
        let spec = spec_value();
        let schemas = spec["components"]["schemas"].as_object().unwrap();
        assert!(schemas.contains_key("ChangeOut"));
        assert!(!schemas.contains_key("TopicView"));
    }

    #[test]
    fn yaml_is_stable() {
        assert_eq!(spec_yaml(), spec_yaml());
    }

    #[test]
    fn destructive_routes_are_the_ones_taking_dry_run() {
        for n in NOTES {
            let dry = ["rename", "archive", "merge", "move", "propose", "accept", "scan", "attach", "cull", "import", "accept-all"].iter().any(|w| n.path.ends_with(w)) || n.path.contains("/undo/");
            assert_eq!(n.destructive, dry, "{}", n.path);
        }
    }
}
