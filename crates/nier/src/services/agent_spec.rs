use serde_json::{Value, json};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use utoipa::OpenApi;

const TAG: &str = "agent";

pub struct Note {
    pub id: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub what: &'static str,
    pub when: &'static str,
    pub destructive: bool,
    pub example: fn() -> Value,
}

fn topic_example() -> Value {
    json!({"id": 12, "name": "dotfiles", "kind": "area", "state": "active", "updated": 1764592000000i64, "open_items": 2, "threads": [{"id": 12, "title": "dotfiles", "state": "active", "archived": false, "last_activity": 1764592000000i64}]})
}

fn change_example() -> Value {
    json!({"id": null, "dry_run": true, "changed": true, "action": "rename", "topic_id": 12, "summary": "renamed to dots", "plan": ["rename dotfiles to dots", "the folder keeps its path"], "hint": "nothing changed yet; send dry_run false to apply"})
}

fn item_example() -> Value {
    json!({"id": 77, "dry_run": false, "changed": true, "hint": "undo with POST /api/agent/undo/77 (dry_run false to apply)", "item": {"id": 40, "kind": "later", "short": "check the backup", "text": "check the backup", "topic_id": 12, "state": "open", "blocking": false, "created": 1764592000000i64, "closed_line": null, "owner": "person", "not_before": null, "after_item": null, "due": false}})
}

pub const NOTES: &[Note] = &[
    Note { id: "spec.get", method: "get", path: "/api/agent", what: "this spec: routes, inputs, errors, workflows", when: "first call of every session, before any other route", destructive: false, example: || json!({"app": "nier", "about": "...", "routes": [], "workflows": []}) },
    Note { id: "topics.list", method: "get", path: "/api/agent/topics", what: "list topics with kind, state, threads and open item counts", when: "to find a topic or see what exists; filter by q (name part) or state", destructive: false, example: || json!([topic_example()]) },
    Note { id: "topics.create", method: "post", path: "/api/agent/topics", what: "create a topic of kind area or task; an existing name answers changed false", when: "a new subject has no topic yet", destructive: false, example: || json!({"changed": true, "topic": topic_example()}) },
    Note { id: "topics.show", method: "get", path: "/api/agent/topics/{reference}", what: "one topic: threads, open item count, last line", when: "before changing a topic, to read what it is", destructive: false, example: topic_example },
    Note { id: "topics.rename", method: "post", path: "/api/agent/topics/{reference}/rename", what: "rename a topic; its folder keeps its path", when: "the name is misleading", destructive: true, example: change_example },
    Note { id: "topics.archive", method: "post", path: "/api/agent/topics/{reference}/archive", what: "archive a topic: stops its workers, keeps files and history searchable", when: "the work is finished and not needed again", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "archive", "topic_id": 12, "summary": "archived", "plan": ["archive the topic, stop its workers, release its slot"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "topics.merge", method: "post", path: "/api/agent/topics/{reference}/merge", what: "merge the conversation, items and in/out/pending files plus the scratch work and out files of a topic into another (files go under from-<id>/), then archive it", when: "two topics are the same work", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "merge_into", "topic_id": 13, "summary": "conversation merged into dotfiles", "plan": ["merge 40 event(s) of dots-old and dotfiles by time into thread 12", "move 1 item(s) to dotfiles", "archive the source topic"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "topics.move", method: "post", path: "/api/agent/topics/{reference}/move", what: "move a topic's threads, items and files under an area topic, then archive the source; thread_name gives its moved thread a clean title in the same change", when: "a topic is a piece of work inside an area", destructive: true, example: change_example },
    Note { id: "topics.info", method: "post", path: "/api/agent/topics/{reference}/info", what: "set goal (one line, 300 chars), notes (markdown, 20 KB) and doc_page (<repo>/topics/...md); an empty string clears a field", when: "a topic needs its goal, its docs page or its notes written", destructive: false, example: || json!({"changed": true, "topic": topic_example()}) },
    Note { id: "topics.folder", method: "get", path: "/api/agent/topics/{reference}/folder", what: "list files of the topic's in/ or out/ folder, newest first (no paths outside those two)", when: "to see what rom gave (in) or what was delivered (out)", destructive: false, example: || json!([{"path": "report.html", "size": 1200, "mtime": 1764592000000i64, "dir": "out"}]) },
    Note { id: "topics.file", method: "get", path: "/api/agent/topics/{reference}/folder/raw", what: "bytes of one file under in/ or out/, type by extension", when: "to read a file listed by the folder route", destructive: false, example: || json!("file bytes, not JSON") },
    Note { id: "threads.move", method: "post", path: "/api/agent/threads/{id}/move", what: "move one thread of a topic to another topic, with its items and a handoff for its worker; refused for the only thread of a topic (merge the topic instead); recorded for undo", when: "a thread belongs to another topic's work", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "move_thread", "topic_id": 12, "summary": "moved experiments from dotfiles to kitty", "plan": ["move experiments from dotfiles to kitty with 2 item(s)", "the worker restarts in the new topic folder with a handoff"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "threads.rename", method: "post", path: "/api/agent/threads/{id}/rename", what: "rename one thread (title, 1 to 100 characters, unique in its topic); recorded for undo", when: "a thread title is misleading, for example the old topic name after a move under an area", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "rename_thread", "topic_id": 12, "summary": "thread kitty-themes renamed to themes", "plan": ["rename the thread kitty-themes of dotfiles to themes"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "threads.archive", method: "post", path: "/api/agent/threads/{id}/archive", what: "archive one thread: it leaves the topic's thread list for its archived threads, its idle worker stops, nothing is deleted; refused while the thread has a running session; recorded for undo", when: "a thread of an area has had no activity for weeks and no open item", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "archive_thread", "topic_id": 12, "summary": "thread kitty-themes archived", "plan": ["archive the thread kitty-themes of dotfiles: hidden from the thread list, kept under archived threads", "stop its idle worker"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "threads.unarchive", method: "post", path: "/api/agent/threads/{id}/unarchive", what: "bring an archived thread back to its topic's thread list; recorded for undo", when: "work starts again in an archived thread", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "unarchive_thread", "topic_id": 12, "summary": "thread kitty-themes unarchived", "plan": ["bring the thread kitty-themes of dotfiles back to the thread list"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "usage.get", method: "get", path: "/api/agent/usage", what: "the header gauge of the person's subscription pool: per family, today and week share, status; the same body as the web app's GET /api/usage; read-only, no per-account data", when: "you need to know how much of the weekly pool is used before a costly run", destructive: false, example: || json!({"model": "pool", "families": [{"name": "claude", "today_pct": 7.7, "today_eur": 3.0, "week_pct": 11.0, "week_eur": 5.5, "serving": 1, "total": 2, "status": "green"}]}) },
    Note { id: "usage.stats", method: "get", path: "/api/agent/stats", what: "the Stats page: the pool priced by topic, family and day over the week; the same body as the web app's GET /api/stats; read-only", when: "you need to know which topics spend the pool", destructive: false, example: || json!({"model": "pool", "pool": {"week_start_ms": 1796169600000i64, "topics": []}}) },
    Note { id: "threads.create", method: "post", path: "/api/agent/threads", what: "add a scratch thread to your own topic, optionally on a given engine (default: the topic's); the name must end with \" (scratch)\"; only area topics take threads; not undoable (archive the thread)", when: "you need a throwaway thread to run something on another engine: create it, switch or message it, then archive it", destructive: false, example: || json!({"dry_run": false, "changed": true, "thread_id": 103, "topic_id": 12, "name": "agy live check (scratch)", "engine": crate::engine::EngineKind::DEFAULT.id(), "plan": ["added the thread agy live check (scratch) to dotfiles"]}) },
    Note { id: "threads.engine", method: "post", path: "/api/agent/threads/{id}/engine", what: "switch a thread of your own topic to another engine, optionally with a model and effort of that engine; the same change as the engine menu: an idle worker is swapped now, else the next message starts on the new engine; a marker shows it in the conversation; never your own thread; only engines that check commands (permission modes, or a configured guard) on a normal thread, any engine on a thread whose name ends with \" (scratch)\"; not undoable (switch back with the same route)", when: "you need to run something on another engine (a live check on another engine) in a scratch thread of your topic", destructive: false, example: || json!({"dry_run": false, "changed": true, "thread_id": 102, "engine": crate::engine::EngineKind::Agy.id(), "model": null, "effort": null, "applies": "next_start", "auto": true, "plan": ["engine Claude Code → Antigravity"]}) },
    Note { id: "threads.worker", method: "get", path: "/api/agent/threads/{id}/worker", what: "the live state of the worker of a thread of your own topic, yourself included: the entry of the web app's worker snapshot (state, turn, hold, bg, and meta with model, effort, context used, size and percent, cache); {\"state\": \"cold\"} when no worker runs", when: "you check a live run in another thread of your topic, such as the context gauge after an engine switch", destructive: false, example: || json!({"state": "idle", "turn": false, "hold": false, "bg": 0, "meta": {"model_id": "gemini-3-pro", "model_name": "gemini-3-pro", "effort": "high", "ctx_used": 21000, "ctx_size": 1000000, "ctx_pct": 2.0, "cache_warm": false, "cache_expires_at": null, "cache_until": null, "warm_until": null, "source": "status"}}) },
    Note { id: "threads.events", method: "get", path: "/api/agent/threads/{id}/events", what: "visible messages of a thread in conversation order after a cursor", when: "to read a conversation page by page: pass the last id as after", destructive: false, example: || json!([{"id": 5, "thread_id": 12, "seq": 3, "ts": 1764592000000i64, "kind": "user_text", "role": "user", "body": {"text": "hello"}}]) },
    Note { id: "threads.events.move", method: "post", path: "/api/agent/threads/{id}/events/move", what: "move a span of a thread's messages (from_event to to_event, default to its end) after the last message of another existing thread, in the same topic or another, with the items made from them; an archived target thread is unarchived in the same change; both workers restart with a handoff; events of an imported session inside the span stay in the source thread; files that the messages name by relative path (out/…, in/…) stay in the source topic's folder; each thread gets a hidden note of the move that its next worker reads; recorded for undo", when: "part of a conversation belongs to another thread that already exists", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "action": "move_events", "topic_id": 12, "summary": "moves 14 events from dotfiles to themes", "plan": ["move 14 events of dotfiles (dotfiles) after the last message of themes (kitty)", "unarchive the thread themes of kitty", "the workers of dotfiles and themes restart with a handoff"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "search.all", method: "get", path: "/api/agent/search", what: "search every topic but private ones: topic names and goals, then session titles and first messages, then messages (word prefixes, by relevance then newest); each hit names topic, thread, date, snippet and event id, archived ones marked", when: "to find where something was discussed when the topic is not known", destructive: false, example: || json!([{"kind": "message", "topic_id": 93, "topic_name": "gitlab-accounts", "thread_id": 120, "thread_title": "gitlab-accounts", "event_id": 608193, "seq": 41, "transcript_id": null, "ts": 1764592000000i64, "snippet": "...the [service] [accounts] of GitLab...", "archived": false}]) },
    Note { id: "sessions.list", method: "get", path: "/api/agent/transcripts", what: "terminal and Nier sessions the inventory knows, filter by topic, state or group (start cwd)", when: "to see unsorted sessions before attaching or culling them", destructive: false, example: || json!([{"id": 3, "engine": "claude-code", "session_id": "abc", "origin": "terminal", "state": "unsorted", "cull_reason": null, "topic_id": null, "thread_id": null, "start_cwd": "/home/u/proj", "started": 1764592000000i64, "ended": null, "title": null, "user_msgs": 4, "bytes": 20000, "first_user": ["fix the build"]}]) },
    Note { id: "sessions.scan", method: "post", path: "/api/agent/transcripts/scan", what: "discover session files, classify, auto-cull and import linked ones; the dry run reports without writing", when: "before sorting sessions, to refresh the inventory", destructive: true, example: || json!({"dry_run": true, "found": 40, "linked": 30, "imported_events": 0, "culled": {"empty": 2, "aborted": 1, "internal": 3}, "redacted_events": 1, "job": 0, "unsorted_groups": 4}) },
    Note { id: "sessions.attach", method: "post", path: "/api/agent/transcripts/{id}/attach", what: "link a terminal session (and its subagents) to a topic, or to one of its threads, and import its events; recorded for undo", when: "an unsorted session belongs to a topic", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "transcript_ids": [3], "action": "attach_session", "summary": "attached 1 session(s) to dotfiles", "plan": ["link 1 session(s) (and their subagents) to thread Main of dotfiles", "import their events once the files are 10 minutes old"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "sessions.cull", method: "post", path: "/api/agent/transcripts/{id}/cull", what: "mark a session culled with a reason and delete its imported events; recorded for undo", when: "a session is throwaway work tied to no subject", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "transcript_ids": [3], "action": "cull_session", "summary": "culled session 3: quick question", "plan": ["mark 1 transcript row(s) culled and delete their imported events"], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "sessions.attach-group", method: "post", path: "/api/agent/transcripts/groups/attach", what: "attach every unsorted session whose start cwd or sort group key equals group to a topic, as one undoable change", when: "a whole folder's sessions belong to one topic", destructive: true, example: || json!({"id": null, "dry_run": true, "changed": true, "transcript_ids": [3, 4], "action": "attach_session", "summary": "attached 2 session(s) to dotfiles", "plan": [], "hint": "nothing changed yet; send dry_run false to apply"}) },
    Note { id: "scratch.sweep", method: "post", path: "/api/agent/scratch/sweep", what: "remove leftovers in topic scratch work/ folders, .claude/worktrees included: git worktrees idle 24 h with no uncommitted change whose HEAD is merged into the main branch and that hold nothing only they have (ignored files other than rebuildable ones, commits only their reflog remembers, an unfinished git operation, refs private to the worktree, changes git hides, a submodule stored in their git folder), and cargo build folders (.rustc_info.json or a CACHEDIR.TAG written by cargo, no git repository inside, nothing cargo does not write at the top) unused for 3 days; symlinks are not followed; a locked worktree, or one holding another worktree or a repository, stays; a build folder also stays while cargo or rustc runs for its project; a folder a process of this user is using is never removed (processes of other users, or that cannot be read, are not seen); a build folder whose cargo lock is held stays, else it is moved to work/.nier-removing-<time>-<n> before the last check, and a leftover of that name goes at the next pass; an unmerged or dirty worktree with no such submodule whose files and history are idle 21 days becomes a Remove or Keep question to the person, 10 open at most, and Remove does nothing if the worktree changed since and is refused if a submodule is stored in its git folder; Nier also runs it daily unless NIER_SCRATCH_SWEEP is off. low_disk true runs one low-disk pass instead, which Nier also does by itself: below 50 GiB free, build folders go oldest first until 80 GiB; folders used in the last hour (6 h while an agent works in the topic) stay unless less than 5 GiB is free; a topic is also trimmed to 40 GiB of build folders, hourly", when: "to see or force the cleanup of merged worktrees and build folders; the dry run lists what would go and what stays with the reason", destructive: true, example: || json!({"dry_run": true, "worktrees": 1, "targets": 1, "asked": 0, "bytes": 5300000000i64, "errors": 0, "entries": [{"topic_id": 12, "kind": "worktree", "path": "/scratch/12/work/old", "bytes": 200000000, "status": "planned"}], "skipped": [{"topic_id": 12, "path": "/scratch/12/work/new", "reason": "changed within 24 h"}]}) },
    Note { id: "todo.import", method: "post", path: "/api/agent/todo/import", what: "import open and check lines of the docs repos (topics, machines, hand-written TODO) as Nier items; map overrides a line's target ('<file>:<line>': topic id, name, new:<name>, general or skip); idempotent", when: "once, to move TODO lines into Nier, or to re-run after docs changed", destructive: true, example: || json!({"dry_run": true, "lines": [], "created_topics": 1, "added": 12, "adopted": 3, "skipped_other_owner": 2}) },
    Note { id: "items.list", method: "get", path: "/api/agent/items", what: "list items (open by default); global when no topic is given; without limit every open one comes back, ended ones stop at 100", when: "to see what is open for rom or for a topic", destructive: false, example: || json!([item_example()["item"].clone()]) },
    Note { id: "items.add", method: "post", path: "/api/agent/items", what: "add a later or check item to a topic with owner person (rom must do or check it: his Later list) or agent (a to-do for that topic's sessions, shown with its tasks, never in rom's list); a to-do of the agent may wait: not_before (YYYY-MM-DD, YYYY-MM-DD HH:MM local, or RFC 3339 with an offset) and or after_item (an item id; items can form a chain), then Nier marks it due and starts the topic's agent; 400 on a wait for owner person; the same open text answers changed false unless it sets another wait; recorded for undo (undo withdraws the item)", when: "something is left for rom to do or to check (owner person), or work handed to a topic's session (owner agent)", destructive: false, example: item_example },
    Note { id: "items.close", method: "post", path: "/api/agent/items/{id}/close", what: "close an item of any kind with a note; it only marks the item closed, a script is not run, a question not answered, a permission not approved; refused for La Poste messages and for imported TODO lines still open in their file; recorded for undo", when: "the item is done", destructive: false, example: item_example },
    Note { id: "items.reopen", method: "post", path: "/api/agent/items/{id}/reopen", what: "reopen a closed item of any kind; refused for La Poste messages and imported TODO lines; recorded for undo", when: "an item was closed by mistake", destructive: false, example: item_example },
    Note { id: "items.update", method: "post", path: "/api/agent/items/{id}/update", what: "change the text of an open item (its short line follows) and or move it to another topic (topic id or name) and or set the wait of a to-do of the agent (not_before, after_item: absent keeps, null clears); any kind, refused for La Poste messages and imported TODO lines, 409 when the item is not open; recorded for undo", when: "an item is worded badly or sits in the wrong topic", destructive: false, example: item_example },
    Note { id: "items.owner", method: "post", path: "/api/agent/items/{id}/owner", what: "give a later or check item to rom (owner person: his Later list) or to the topic's sessions (owner agent: their to-do); open items only, refused for La Poste messages and imported TODO lines; recorded for undo", when: "an item sits in the wrong list: rom's Later holds work for the sessions, or the reverse", destructive: false, example: item_example },
    Note { id: "sort.runs", method: "get", path: "/api/agent/sort/runs", what: "recent sort runs", when: "to wait for a run to finish", destructive: false, example: || json!([{"id": 3, "topic_id": 70, "state": "running", "folders": 70, "created": 1764592000000i64, "finished": null, "kind": "full"}]) },
    Note { id: "sort.proposals", method: "get", path: "/api/agent/sort/proposals", what: "sort proposals, filter by state (pending, accepted, refused) or run", when: "to review what a sort run proposed", destructive: false, example: || json!([{"id": 9, "run_id": 3, "topic_id": 5, "action": "thread_of", "target": "dotfiles", "reason": "belongs to dotfiles", "state": "pending", "created": 1764592000000i64, "topic": "kitty"}]) },
    Note { id: "sort.propose", method: "post", path: "/api/agent/sort/propose", what: "start a sort run over all topics (one model worker); the dry run answers the input count", when: "topics are unsorted and rom wants a sort", destructive: true, example: || json!({"dry_run": true, "inputs": 70, "hint": "nothing started; send dry_run false to start a sort run over these topics"}) },
    Note { id: "sort.propose-sessions", method: "post", path: "/api/agent/sort/sessions/propose", what: "start a sort run over the groups of unsorted sessions (git top-level, home, scratch or the start folder; one model worker); the dry run answers the group count", when: "unsorted sessions exist after a scan and rom wants them placed", destructive: true, example: || json!({"dry_run": true, "inputs": 4, "hint": "nothing started; send dry_run false to start a sort run over these session groups"}) },
    Note { id: "sort.accept-all", method: "post", path: "/api/agent/sort/accept-all", what: "apply every pending proposal (of one run when run_id is given), each recorded for undo; a failing one is reported and the rest go on", when: "after reading the dry run list and finding every line right", destructive: true, example: || json!([{"proposal_id": 9, "action": "attach_session", "target": "dotfiles", "result": "would apply: attached 3 session(s) to dotfiles"}]) },
    Note { id: "sort.accept", method: "post", path: "/api/agent/sort/proposals/{id}/accept", what: "apply a pending proposal, optionally with an edited action or target; recorded for undo", when: "after reading the topic, when the proposal is right or fixable by an edit", destructive: true, example: || json!({"dry_run": true, "proposal_id": 9, "state": "pending", "change": change_example()}) },
    Note { id: "sort.refuse", method: "post", path: "/api/agent/sort/proposals/{id}/refuse", what: "refuse a pending proposal with a reason", when: "the proposal is wrong", destructive: false, example: || json!({"id": 9, "run_id": 3, "topic_id": 5, "action": "archive", "target": null, "reason": "done for 60 days", "state": "refused", "created": 1764592000000i64, "topic": "kitty"}) },
    Note { id: "sort.applied", method: "get", path: "/api/agent/sort/applied", what: "changes applied by sort or by agents, newest first, with who did them and whether undone", when: "to find the id to undo, or to report what was changed", destructive: false, example: || json!([{"id": 4, "proposal_id": 9, "action": "rename", "topic_id": 12, "topic": "dots", "target": "dots", "actor": "agent:phase-b", "applied": 1764592000000i64, "undone": null, "summary": "renamed to dots"}]) },
    Note { id: "undo", method: "post", path: "/api/agent/undo/{id}", what: "undo an applied change: names, kinds, archive state, threads, items (closed, reopened, edited or given ones go back, an added one is withdrawn), events and moved files go back", when: "a change was wrong; refused (409) while a later change on the same topic or item stands, or the item changed since", destructive: true, example: || json!({"applied_id": 4, "dry_run": true, "undone": false, "changes": ["rename dots back to dotfiles"], "hint": "nothing changed yet; send dry_run false to undo"}) },
    Note { id: "writes.list", method: "get", path: "/api/agent/writes", what: "the log of agent writes (time, key, route, status, summary)", when: "to report what agents did", destructive: false, example: || json!([{"id": 1, "ts": 1764592000000i64, "key_name": "phase-b", "route": "POST /api/agent/topics/{reference}/rename", "status": 200, "summary": "rename dotfiles (12): renamed to dots", "applied_id": 4}]) },
];

pub fn workflows() -> Value {
    json!([
        {"id": "auto-sort", "when": "proposals are pending and rom wants them reviewed and applied", "steps": [
            "GET /api/agent/sort/proposals?state=pending",
            "for each: GET /api/agent/topics/{topic_id} and read it; never accept on the proposal text alone",
            "POST /api/agent/sort/proposals/{id}/accept with dry_run true (add action or target to edit); show the plan",
            "same call with dry_run false, or POST .../refuse with a reason",
            "finish with one POST /api/agent/items kind later in the General topic: 'Auto-sort applied N changes (ids ...); undo in Sort > Applied'"]},
        {"id": "todo-import", "when": "TODO lines of the docs repos should become Nier items", "steps": [
            "POST /api/agent/todo/import with dry_run true; read every line and its target",
            "fix wrong or unknown targets with map {'<file>:<line>': topic id | name | new:<name> | general | skip} and repeat the dry run until it is right",
            "same call with dry_run false",
            "verify: the added plus adopted counts match the dry run, and GET /api/agent/items?topic= shows them"]},
        {"id": "undo", "when": "an applied change was wrong or rom asks to take it back", "steps": [
            "GET /api/agent/sort/applied to find the id (undone is null)",
            "POST /api/agent/undo/{id} with dry_run true and show the changes",
            "same call with dry_run false; on 409 undo the later change first or stop"]},
        {"id": "session-sort", "when": "terminal sessions are unsorted and rom wants them placed", "steps": [
            "POST /api/agent/transcripts/scan with dry_run true, then dry_run false",
            "POST /api/agent/sort/sessions/propose with dry_run true (the group count), then dry_run false",
            "poll GET /api/agent/sort/runs until the run is done",
            "continue with auto-sort: proposals with a group_key read GET /api/agent/transcripts?state=unsorted&group=<group_key>; attach_session needs an existing topic, new_topic creates one, cull is for one-off throwaway work"]},
        {"id": "sort-run", "when": "topics are unsorted and rom wants a sort run", "steps": [
            "POST /api/agent/sort/propose with dry_run true (the input count), then dry_run false",
            "poll GET /api/agent/sort/runs until the run is done",
            "continue with auto-sort"]}
    ])
}

const ABOUT: &str = "Nier is rom's workbench for Claude work: topics (areas and tasks) holding conversations, items (later and check) and files, plus terminal sessions waiting to be sorted. An agent may read topics, items, sessions and sort proposals, create and rename topics, merge, move and archive them, attach or cull sessions, import TODO lines, run sort runs and accept or refuse proposals, and undo its own changes. No route answers pending questions or permissions or runs scripts; agents may close, reopen, update items and change their owner, which only marks or edits them.";

const AUTH: &str = "Authorization: Bearer <key>; read keys may only GET";

const RULES: &[&str] = &[
    "destructive routes default to dry_run true: read the plan, then send dry_run false to apply",
    "a topic is given by id or exact name; a partial name answers 409 with candidates",
    "every applied change returns an id, undone with POST /api/agent/undo/{id}",
    "after bulk changes leave rom one later item in General summarising them",
    "each user has their own Nier (rom 127.0.0.1:7340, work 127.0.0.1:7341)",
];

const MEANINGS: &[(&str, &str)] = &[
    ("reference", "topic id or exact name"),
    ("q", "part of the topic name"),
    ("state", "state to filter by"),
    ("/api/agent/topics state", "topic state to filter by (active, dormant, archived)"),
    ("/api/agent/items state", "item state to filter by (open by default, or closed)"),
    ("/api/agent/transcripts state", "session state to filter by (unsorted, attached, culled)"),
    ("/api/agent/sort/proposals state", "pending, accepted or refused"),
    ("needs_you", "true to list only topics that wait for rom"),
    ("limit", "most rows to answer"),
    ("/api/agent/search q", "words to find, each as a word prefix; under 2 characters answers nothing"),
    ("topic", "topic id or exact name; `general` is the general topic, else the one Chat topic; the General topic when an item has none"),
    ("/api/agent/transcripts topic", "only sessions of this topic"),
    ("/api/agent/transcripts/{id}/attach topic", "topic id or exact name to attach to"),
    ("/api/agent/transcripts/{id}/attach thread", "thread id or exact title in that topic; default the topic's first thread"),
    ("/api/agent/transcripts/groups/attach topic", "topic id or exact name to attach to"),
    ("/api/agent/transcripts/groups/attach thread", "thread id or exact title in that topic; default the topic's first thread"),
    ("kind", "item kind: later or check"),
    ("/api/agent/topics kind", "area or task"),
    ("POST /api/agent/topics state", "state of the new topic (active or dormant)"),
    ("/api/agent/items topic", "topic id or exact name"),
    ("/api/agent/topics name", "name of the new topic"),
    ("name", "the new name"),
    ("/api/agent/topics goal", "one line goal"),
    ("goal", "one line goal, 300 chars; empty string clears"),
    ("notes", "markdown notes, 20 KB; empty string clears"),
    ("doc_page", "docs page <repo>/topics/...md; empty string clears"),
    ("text", "what has to be done or checked"),
    ("owner", "person: rom must do or check it (his Later list); agent: a to-do for the topic's sessions, never in rom's list"),
    ("note", "closing note"),
    ("not_before", "agent to-dos only: YYYY-MM-DD (09:00), YYYY-MM-DD HH:MM local, or RFC 3339 with an offset; not due before it"),
    ("after_item", "agent to-dos only: id of the item this one comes after; due once that one is over"),
    ("reason", "why"),
    ("into", "topic id or exact name to merge into"),
    ("area", "area topic id or exact name to move under"),
    ("dry_run", "default true; false applies"),
    ("run", "sort run id"),
    ("run_id", "only proposals of this sort run"),
    ("action", "edited action instead of the proposed one"),
    ("target", "edited target instead of the proposed one"),
    ("map", "'<file>:<line>': topic id, name, new:<name>, general or skip"),
    ("group", "start folder or sort group key of the sessions"),
    ("after", "id of the last event already read; the next ones come in conversation order"),
    ("dir", "in or out"),
    ("path", "file path under the folder, as listed by the folder route"),
    ("id", "row id"),
    ("/api/agent/threads/{id}/events id", "thread id"),
    ("/api/agent/threads/{id}/events/move id", "thread id the messages come from"),
    ("from_event", "event id of the first message to move (from threads.events or search)"),
    ("to_event", "event id of the last message to move; default the last one of the thread"),
    ("to_thread", "id of the existing thread that receives them, in any topic; an archived one is unarchived"),
    ("/api/agent/items/{id}/close id", "item id"),
    ("/api/agent/items/{id}/reopen id", "item id"),
    ("/api/agent/items/{id}/update id", "item id"),
    ("/api/agent/items/{id}/owner id", "item id"),
    ("/api/agent/items/{id}/owner owner", "person: rom's Later list; agent: a to-do for the topic's sessions"),
    ("/api/agent/items/{id}/update text", "new text, 1 to 2000 characters"),
    ("/api/agent/items/{id}/update topic", "topic id or name to move the item to"),
    ("/api/agent/sort/proposals/{id}/accept id", "proposal id"),
    ("/api/agent/sort/proposals/{id}/refuse id", "proposal id"),
    ("/api/agent/transcripts/{id}/attach id", "transcript id"),
    ("/api/agent/transcripts/{id}/cull id", "transcript id"),
    ("/api/agent/undo/{id} id", "applied change id from a change answer or GET /api/agent/sort/applied"),
    ("/api/agent/sort/proposals/{id}/refuse reason", "why the proposal is wrong"),
    ("/api/agent/transcripts/{id}/cull reason", "why the session is throwaway"),
];

const ERRORS: &[(&str, &str)] = &[
    ("400", "bad input"),
    ("401", "no key, or a wrong key"),
    ("403", "a read key on a write, or an item agents may not change (La Poste message, imported TODO line)"),
    ("404", "topic, row or file not found"),
    ("409", "conflict: partial name with candidates, a later change stands, or the state does not allow it"),
    ("413", "file too large"),
];

const ERROR_OVERRIDES: &[(&str, &str, &str)] = &[
    ("/api/agent/undo/{id}", "409", "a later change on the same topic stands: undo that one first"),
    ("/api/agent/threads/{id}/events/move", "400", "from_event and to_event are not a span of that thread, to_thread is that thread, the span holds a clear or rewind, or it would leave the Chat without a message"),
    ("/api/agent/threads/{id}/events/move", "409", "a thread of the move works, waits for an answer or receives a message, the target thread is done or its topic archived, the messages or the workers changed during the move, or (undo) a later change stands"),
    ("/api/agent/topics/{reference}", "409", "partial name: the answer lists candidates"),
    ("/api/agent/items/{id}/close", "403", "the item is a La Poste message or an imported TODO line"),
    ("/api/agent/items/{id}/reopen", "403", "the item is a La Poste message or an imported TODO line"),
    ("/api/agent/items/{id}/owner", "403", "the item is a La Poste message or an imported TODO line"),
    ("/api/agent/items/{id}/owner", "409", "the item is not open"),
    ("/api/agent/items/{id}/update", "403", "the item is a La Poste message or an imported TODO line"),
    ("/api/agent/items/{id}/update", "409", "the item is not open, or a partial topic name is ambiguous"),
    ("/api/agent/sort/proposals/{id}/accept", "409", "the proposal is not pending, or a later change stands"),
    ("/api/agent/sort/proposals/{id}/refuse", "409", "the proposal is not pending"),
    ("/api/agent/sort/propose", "409", "a sort run is already running"),
    ("/api/agent/sort/sessions/propose", "409", "a sort run is already running"),
    ("/api/agent/topics/{reference}/folder/raw", "413", "the file is too large to answer"),
];

#[derive(Serialize)]
pub struct Route {
    pub id: String,
    pub method: String,
    pub path: String,
    pub does: String,
    pub when: String,
    pub params: BTreeMap<String, String>,
    pub body: Option<BTreeMap<String, String>>,
    pub destructive: bool,
    pub answer: Value,
    pub errors: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub struct Workflow {
    pub id: String,
    pub when: String,
    pub steps: Vec<String>,
}

#[derive(Serialize)]
pub struct Spec {
    pub app: &'static str,
    pub about: &'static str,
    pub auth: &'static str,
    pub rules: &'static [&'static str],
    pub routes: Vec<Route>,
    pub workflows: Vec<Workflow>,
}

fn note_for(method: &str, path: &str) -> Option<&'static Note> {
    NOTES.iter().find(|n| n.method == method && n.path == path)
}

fn meaning(method: &str, path: &str, name: &str) -> String {
    let specific = format!("{path} {name}");
    let typed = format!("{} {specific}", method.to_uppercase());
    MEANINGS
        .iter()
        .find(|(k, _)| *k == typed)
        .or_else(|| MEANINGS.iter().find(|(k, _)| *k == specific))
        .or_else(|| MEANINGS.iter().find(|(k, _)| *k == name))
        .map(|(_, v)| (*v).to_string())
        .unwrap_or_else(|| name.to_string())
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

fn body_fields(doc: &Value, op: &Value, method: &str, path: &str, destructive: bool) -> Option<BTreeMap<String, String>> {
    let schema = &op["requestBody"]["content"]["application/json"]["schema"];
    let name = schema.get("$ref")?.as_str()?.strip_prefix("#/components/schemas/")?;
    let def = &doc["components"]["schemas"][name];
    let required: BTreeSet<&str> = def["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let fields: BTreeMap<String, String> = def["properties"]
        .as_object()?
        .keys()
        .map(|k| {
            let m = if k == "dry_run" && !destructive { "true runs every check and answers the plan (empty when nothing would change) without writing; default false".to_string() } else { meaning(method, path, k) };
            (k.clone(), if required.contains(k.as_str()) { format!("required: {m}") } else { m })
        })
        .collect();
    (!fields.is_empty()).then_some(fields)
}

fn build(doc: &Value) -> Spec {
    let mut routes = Vec::new();
    for (method, path) in agent_operations(doc) {
        let op = &doc["paths"][&path][&method];
        let Some(note) = note_for(&method, &path) else { continue };
        let params = op["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["name"].as_str())
            .map(|n| (n.to_string(), meaning(&method, &path, n)))
            .collect();
        let mut errors: BTreeMap<String, String> = BTreeMap::new();
        errors.insert("401".into(), ERRORS[1].1.into());
        for code in op["responses"].as_object().into_iter().flatten().map(|(c, _)| c) {
            if code == "403" && method == "get" {
                continue;
            }
            if let Some((_, m)) = ERRORS.iter().find(|(c, _)| c == code) {
                errors.insert(code.clone(), (*m).to_string());
            }
        }
        for (p, code, m) in ERROR_OVERRIDES {
            if *p == path && errors.contains_key(*code) {
                errors.insert((*code).to_string(), (*m).to_string());
            }
        }
        routes.push(Route {
            id: note.id.to_string(),
            method: method.to_uppercase(),
            path: path.clone(),
            does: note.what.to_string(),
            when: note.when.to_string(),
            params,
            body: body_fields(doc, op, &method, &path, note.destructive),
            destructive: note.destructive,
            answer: (note.example)(),
            errors,
        });
    }
    routes.sort_by(|a, b| a.id.cmp(&b.id));
    let workflows = workflows()
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| Workflow {
            id: w["id"].as_str().unwrap_or_default().to_string(),
            when: w["when"].as_str().unwrap_or_default().to_string(),
            steps: w["steps"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        })
        .collect();
    Spec { app: "nier", about: ABOUT, auth: AUTH, rules: RULES, routes, workflows }
}

pub fn spec() -> Spec {
    build(&serde_json::to_value(crate::ApiDoc::openapi()).expect("openapi json"))
}

pub fn spec_value() -> Value {
    serde_json::to_value(spec()).expect("agent spec json")
}

pub fn spec_yaml() -> String {
    yaml_serde::to_string(&spec()).expect("agent spec yaml")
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
    fn spec_holds_only_agent_routes_and_the_workflows() {
        let spec = spec_value();
        for r in spec["routes"].as_array().unwrap() {
            assert!(r["path"].as_str().unwrap().starts_with("/api/agent"), "{r}");
        }
        assert!(spec["workflows"].as_array().unwrap().iter().any(|w| w["id"] == "auto-sort"));
        let undo = spec["routes"].as_array().unwrap().iter().find(|r| r["id"] == "undo").unwrap();
        assert!(undo["destructive"].as_bool().unwrap());
        assert_eq!(undo["method"], "POST");
    }

    #[test]
    fn every_route_carries_the_keys_agent_client_reads() {
        let spec = spec_value();
        for k in ["app", "about", "auth", "rules", "routes", "workflows"] {
            assert!(!spec[k].is_null(), "{k}");
        }
        let mut ids = BTreeSet::new();
        for r in spec["routes"].as_array().unwrap() {
            for k in ["id", "method", "path", "does", "when", "params", "body", "destructive", "answer", "errors"] {
                assert!(r.get(k).is_some(), "{} lacks {k}", r["path"]);
            }
            for k in ["id", "method", "path", "does", "when"] {
                assert!(r[k].as_str().is_some_and(|s| !s.is_empty()), "{} empty {k}", r["path"]);
            }
            assert!(r["errors"]["401"].is_string());
            assert!(ids.insert(r["id"].as_str().unwrap().to_string()), "duplicate id");
        }
        for w in spec["workflows"].as_array().unwrap() {
            assert!(w["id"].is_string() && w["when"].is_string() && !w["steps"].as_array().unwrap().is_empty());
        }
        let merge = spec["routes"].as_array().unwrap().iter().find(|r| r["id"] == "topics.merge").unwrap();
        assert!(merge["body"]["into"].as_str().unwrap().starts_with("required"));
        assert!(merge["params"]["reference"].is_string());
    }

    #[test]
    fn yaml_is_stable() {
        assert_eq!(spec_yaml(), spec_yaml());
    }

    #[test]
    fn destructive_routes_are_the_ones_taking_dry_run() {
        for n in NOTES {
            let dry = ["rename", "archive", "merge", "move", "propose", "accept", "scan", "attach", "cull", "import", "accept-all", "sweep"].iter().any(|w| n.path.ends_with(w)) || n.path.contains("/undo/");
            assert_eq!(n.destructive, dry, "{}", n.path);
        }
    }
}
