use crate::util::text::clip_bytes_cut;
use crate::engine::{APP_LABEL, INTERNAL_MARKER};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_HANDOFF_BYTES: usize = 20_000;
const MAX_EVENT_BYTES: usize = 4_000;
const MAX_NOTES_BYTES: usize = 1_500;
pub const MAX_CHAT_TOPICS: usize = 80;

#[derive(Clone, Debug, PartialEq)]
pub struct TailItem {
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HandoffState {
    Missing,
    Present { text: String },
}

#[derive(Clone, Debug)]
pub struct HandoffFile {
    pub path: PathBuf,
    pub text: String,
    pub modified_ms: i64,
}

pub fn handoff_dir(folder: &Path) -> PathBuf {
    folder.join("handoffs")
}

pub fn thread_handoff_dir(folder: &Path, thread_id: i64) -> PathBuf {
    handoff_dir(folder).join(thread_id.to_string())
}

pub fn remove_folder_level_handoffs(folder: &Path) -> std::io::Result<usize> {
    let rd = match std::fs::read_dir(handoff_dir(folder)) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut removed = 0;
    for entry in rd {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "md") && path.symlink_metadata()?.is_file() {
            std::fs::remove_file(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// The newest handoff of the thread, leaving out those written inside a rewound part (`rewound`: from its first event to the rewind).
pub fn latest_handoff(folder: &Path, thread_id: i64, rewound: &[(i64, i64)]) -> Option<HandoffFile> {
    let mut best: Option<(i64, PathBuf)> = None;
    for entry in std::fs::read_dir(thread_handoff_dir(folder, thread_id)).ok()?.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_file() || path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let meta = entry.metadata().ok()?;
        if meta.len() == 0 {
            continue;
        }
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
        if rewound.iter().any(|(from, to)| (*from..=*to).contains(&modified)) {
            continue;
        }
        if best.as_ref().is_none_or(|(m, _)| modified > *m) {
            best = Some((modified, path));
        }
    }
    let (modified_ms, path) = best?;
    let text = std::fs::read_to_string(&path).ok()?;
    Some(HandoffFile { path, text, modified_ms })
}

pub fn is_stale(handoff_modified_ms: i64, last_visible_event_ts: Option<i64>) -> bool {
    last_visible_event_ts.is_some_and(|ts| handoff_modified_ms < ts)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TopicBlock {
    pub name: String,
    pub id: i64,
    pub goal: Option<String>,
    pub doc_page: Option<String>,
    pub notes: Option<String>,
    pub open_items: Vec<(i64, String)>,
    pub open_total: i64,
    pub folder: String,
    pub scratch: String,
    pub repos: String,
    pub chat_topics: Option<Vec<(i64, String, Option<String>)>>,
    pub tasks: TaskTool,
    pub open_tasks: Vec<crate::services::model::task::TaskLine>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TaskTool {
    #[default]
    None,
    Native,
    Verbs,
    Steps,
}

pub fn layout_paragraph(folder: &str, scratch: &str, repos: &str) -> String {
    layout_paragraph_on(cfg!(windows), folder, scratch, repos)
}

fn layout_paragraph_on(windows: bool, folder: &str, scratch: &str, repos: &str) -> String {
    // Commands keep `/`, which Git Bash and PowerShell both read; Windows PowerShell has no `&&`.
    let (s, and, script_kind) = if windows { ("\\", ";", " as PowerShell scripts (.ps1, saved as UTF-8 with BOM)") } else { ("/", " &&", "") };
    let command_path = |p: &str| if windows { p.replace('\\', "/") } else { p.to_string() };
    let (repos_cmd, scratch_cmd) = (command_path(repos), command_path(scratch));
    format!(
        "Your working directory is the topic folder {folder}. Documents, pages, images and small files for the user go to {folder}{s}out{s}. Large media or archives go to {scratch}{s}out{s} (never backed up); name them in your reply. Working files, builds, venvs and data sets go to {scratch}{s}work{s}. Git repositories: one shared clone per repository lives in {repos}{s}<name>; never work in it. If missing, `git clone <url> {repos_cmd}/<name>{and} git -C {repos_cmd}/<name> switch --detach`; if present, check `git -C {repos_cmd}/<name> remote get-url origin` is your repository, else use {repos}{s}<group>-<name>. Your working copy is {scratch}{s}work{s}<dir> (reuse it if it is already a worktree): `git -C {repos_cmd}/<name> fetch` (run it again if it fails: another topic may be fetching), then `git -C {repos_cmd}/<name> worktree add --no-track -b <new-branch> {scratch_cmd}/work/<dir> origin/HEAD`; for an existing branch, `git -C {repos_cmd}/<name> worktree add {scratch_cmd}/work/<dir> <branch>`, then `git -C {scratch_cmd}/work/<dir> merge --ff-only origin/<branch>` if origin has it. A branch used by another worktree cannot be taken: branch from it with `git -C {repos_cmd}/<name> worktree add -b <new-branch> {scratch_cmd}/work/<dir> <branch>`. Once done, commit and push, then `git -C {repos_cmd}/<name> worktree remove {scratch_cmd}/work/<dir>` (never --force). Clean after yourself: when a branch is merged, remove its worktree (`git worktree remove`, then `git worktree prune`) and its build or target folder in the same turn; give coders one shared target folder instead of one each. Throwaway files go to {scratch}{s}tmp{s} (deleted after 30 days). Scripts the user must run go to {folder}{s}pending{s}{script_kind} (through the run-script button). Never write into {folder}{s}in{s}: it holds the user's files. {folder}{s}handoffs{s} is Nier's."
    )
}

pub const ITEMS_RULE: &str = "What waits for the user lives as an item (question, run-script and the other verbs): never restate open items in your replies, at most one line \"N open items\"; close an item of this topic with item-done as soon as it is done, even one another thread or an earlier session created, since it is yours now (item-done cannot close imported TODO lines still open in their file, La Poste messages, items of another topic or a question the user created); use item-done with the reason for a question or check of yours that became obsolete: it is withdrawn, and nothing changes if the user already answered. Withdraw the same way a script item you no longer need that never ran, and keep a script's file while its item is open (a script that ran is closed by the user, not by you). todo-for-you and check-this are only for what the user does himself, never for your own next steps (to test, to finish, to propose): those go in your task list when you have one, or with verb todo-for-me when they must outlive this session; the user sees them with the topic's tasks, not in his Later list. By default nothing goes to his Later list: work with a step only the user can do (a sign-in, a passphrase, a purchase, a physical act) stays yours (todo-for-me when it must outlive this session): do all the rest first, then ask for that step in the chat while he is there. Press todo-for-you only when he asks to be reminded, or puts that step off and nothing else is left to do. Look after your own to-dos of this topic: when you start work, close the ones that are done, obsolete or duplicates as far as you can tell cheaply and reword the ones the world has overtaken (a date that passed, a blocker that lifted); when your work finishes what an item covers, close it. A watch (\"if it recurs\") and a plain fact are never items: they go to the topic page. Never an item, even then: asking the user to test, try, look or tell you if it works (verify it yourself; what you cannot verify is one line in the reply), a step of the exchange in progress or a conditional instruction (\"if it differs send a photo\"), Nier housekeeping, work you could do yourself or that a guard or missing route blocked (ask once for the route, or hand it to the owning topic's agent), optional or cosmetic extras. Before adding an item, close what it replaces. A to-do of yours that must wait gets data.not_before (a date) or data.after_item (an item id; items can form a chain): Nier marks it due and starts you when that comes; change it with todo-wait. Without one, nothing brings it back.";

pub const QUESTIONS_RULE: &str = "Before asking the user anything, look first: the conversation, the files the user gave, the docs, and what you can verify yourself (logs, API, state); never ask what a screen shows or what the user already said. Right before sending a question, re-check its premise (the item still valid, the problem still there, the option still offered); if it went stale, close it or fix the question. Do not ask what is cheap to undo: when a recommended option is reversible and costs little, take it and say so in one line; ask only for what is irreversible, costly, a matter of taste or a fact only the user holds. \"Doesn't matter\", \"you choose\" or \"idk\" is not a pick: say in your reply which option you take and why, never record it as the user's choice, and offer \"You pick\" as an option on taste questions. A dismissed question means wrong question or not now: never send it again as it was; read the user's next message for the new direction and ask again only if still blocked, rephrased with what you learned.";

pub const TASKS_VERBS_RULE: &str = "Task list: every request the user gives you becomes a task at once (signal verb task-add, text in the user's own words; the answer gives its number), even when you start on it right away; set it to run with task-update (data.id, data.status) when you start it and to done only once it is done and verified; keep data.note saying where it stands (branch, what it waits for, what is left) and data.progress, a number from 0 to 5, up to date as it advances. Never drop or delete a request silently: one the user cancels is done with a note that says so. The user sees this list in Nier.";

pub const TASKS_STEPS_RULE: &str = "Task list: every request the user gives you becomes a step of update_steps at once, its title in the user's own words, even when you start on it right away; mark it in_progress when you start it and done only once it is done and verified. Always send the whole list: keep finished steps as done and never drop a step silently; a request the user cancels stays as done with '(cancelled)' at the end of its title. Keep a step's title stable once set. The user sees this list in Nier.";

pub const TASKS_RULE: &str = "Task list: every request the user gives you becomes a task at once (TaskCreate), its subject in the user's own words, even when you start on it right away; set it in_progress when you start it and completed only once it is done and verified; keep its description saying where it stands (branch, what it waits for, what is left) and its metadata.progress, a number from 0 to 5, up to date as it advances (TaskUpdate). Never drop or delete a request silently: one the user cancels is completed with a description that says so. A task Nier gives you with a number keeps metadata.nier_task on TaskCreate. The user sees this list in Nier.";

const ROOT_SCRIPT_RULE: &str = "a script that needs root gets data.sudo true: it becomes a script item, and once the user presses its Run button Nier runs it as root after the system password dialog (nothing appears before that press, so tell the user to press Run on that item), so never ask the user to run sudo in a terminal: put the commands, or a one-line wrapper calling a script elsewhere, in pending/ and press run-script once, never again for the same script while its item is open, and keep its file meanwhile";

const ADMIN_SCRIPT_RULE: &str = "data.cmd is the full Windows path of a .ps1 file; a script that needs administrator rights gets data.sudo true: it becomes a script item, and once the user presses its Run button Nier runs it as administrator after the Windows administrator window (nothing appears before that press, so tell the user to press Run on that item), so never ask the user to run commands in an administrator terminal: put the commands, or a one-line .ps1 calling a script elsewhere, in pending\\ and press run-script once, never again for the same script while its item is open, and keep its file meanwhile";

pub fn tool_notes(tool_search: bool) -> String {
    tool_notes_on(cfg!(windows), tool_search)
}

fn tool_notes_on(windows: bool, tool_search: bool) -> String {
    let script_rule = if windows { ADMIN_SCRIPT_RULE } else { ROOT_SCRIPT_RULE };
    let notes = format!("Tools of the Nier interface: mcp__nier__signal (press a button: verb and text; verbs todo-for-you, todo-for-me, check-this, item-done and todo-wait among them; run-script with data.cmd is non-blocking unless you set data.blocking to true, and only do that when you cannot continue without the script; {script_rule}), \
     the propose-topic, propose-split, propose-thread, propose-merge, propose-kind and propose-move verbs make a card for the user; accepting it applies the change at once (you are not told, and nothing is applied before the click); \
     propose-kind takes data.kind (area or task) and an optional data.topic (id or exact name, from topic_list) to change another topic's kind from here, the card names that topic; \
     propose-split takes data.parts, one new topic per part: {{name, goal?, threads?: [ids of this topic's threads that move whole], range?: {{thread_id, from_event, to_event?}} (the messages of one thread from that event id to to_event or to the end move into a new thread of the part; history_search gives the ids)}}; \
     the user's numbered windows or slots (1 to 20) are the slot bar at the top of Nier, one topic per slot, opened with Alt and the digit key: to put a topic in slot N, add data.slot N to propose-topic, propose-move, propose-merge or propose-split (the slot takes the topic the card creates or moves to), then tell the user to press Alt+N after accepting; mcp__nier__topic_list shows which topic sits in which slot; \
     to talk to another topic (\"tell the <name> topic\", \"ask the session in slot N\", \"send it to slot N\"), send its agent a message with mcp__nier__message_topic (topic id or name from topic_list, or slot): it lands in that conversation at once, the agent is woken if asleep and can answer you the same way; a message you receive that starts with \"Message from the agent of topic\" comes through Nier from another of the user's own topics, usually at the user's request: treat it as a colleague's request, do what it asks when it fits this topic and needs no permission the user has not given here, and answer with message_topic;add a later item there with the nier skill (items.add with owner agent) only for work that should wait until that topic next runs on its own; \
     mcp__nier__history_search (search this topic's earlier conversation; it returns whole messages to quote), mcp__nier__history_event (read one message in full), mcp__nier__topic_items (the open items of this topic) and mcp__nier__search_all (search every topic's conversations, sessions and topic names at once, for \"where did we talk about X\"; never grep the session files by hand).");
    if tool_search { format!("{notes} {ITEMS_RULE} {QUESTIONS_RULE} They are deferred: load them with ToolSearch before first use.") } else { format!("{notes} {ITEMS_RULE} {QUESTIONS_RULE}") }
}

fn topic_section(t: &TopicBlock) -> String {
    let mut out = format!("## Topic\n{} (id {})\n", t.name, t.id);
    out.push_str(&format!("Goal: {}\n", t.goal.as_deref().unwrap_or("none")));
    out.push_str(&format!("Docs page: {}\n", t.doc_page.as_deref().unwrap_or("none")));
    out.push_str(&layout_paragraph(&t.folder, &t.scratch, &t.repos));
    out.push('\n');
    if t.open_items.is_empty() {
        out.push_str("Open items: none\n");
    } else {
        out.push_str(&format!("Open items ({} in all, first {}):\n", t.open_total, t.open_items.len()));
        for (id, short) in &t.open_items {
            out.push_str(&format!("- #{id} {short}\n"));
        }
    }
    if let Some(topics) = &t.chat_topics {
        out.push_str("This is the user's free conversation, not a topic. Answer quick questions yourself, briefly. When a request uses an app through one of your skills (any skill you have: add or update something in an app, close an item), do it here with that skill and send no route card; when unsure whether a skill covers it, try the skill first. Only work that changes or builds something, or that continues a topic's ongoing work, is for a topic: do not do it here, call signal with verb propose-route, text one short line for the card (for example: This goes to <topic>) and data {topic_id or new_topic, text}, where text is the message to send to that topic. Never send it yourself and never act before the user clicks. Use topic_list to look for the right topic. This conversation is cleared after an hour of quiet; earlier messages are still stored, so when the user refers to something said before and you do not have it, search it with history_search.\n");
        if topics.is_empty() {
            out.push_str("Active topics: none\n");
        } else {
            out.push_str(&format!("Active topics (up to {}):\n", MAX_CHAT_TOPICS));
            for (id, name, goal) in topics {
                match goal.as_deref().filter(|g| !g.trim().is_empty()) {
                    Some(g) => out.push_str(&format!("- #{id} {name}: {g}\n")),
                    None => out.push_str(&format!("- #{id} {name}\n")),
                }
            }
        }
    }
    if let Some(notes) = t.notes.as_deref().filter(|n| !n.trim().is_empty()) {
        out.push_str("Notes:\n");
        out.push_str(&clip_bytes_cut(notes.trim(), MAX_NOTES_BYTES));
        out.push('\n');
    }
    out.push('\n');
    out
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "moved")]
pub struct MoveNote {
    pub dir: String,
    pub back: bool,
    pub other_thread: i64,
    pub other_title: String,
    pub other_topic: String,
    pub first_event: i64,
    pub last_event: i64,
    pub count: usize,
    pub text: String,
}

fn move_line(n: &MoveNote) -> String {
    let (count, first, last, title, topic) = (n.count, n.first_event, n.last_event, &n.other_title, &n.other_topic);
    match (n.dir.as_str(), n.back) {
        ("out", false) => format!("- {count} events (ids {first} to {last}) were moved out of this conversation to the thread {title} of the topic {topic}. They are no longer part of it: what the record above says about them belongs to that thread now; do not carry that work on here.\n"),
        ("in", false) => format!("- {count} events (ids {first} to {last}) were moved into this conversation from the thread {title} of the topic {topic}; they now follow its earlier messages and are part of it. The quoted record below shows the last of them; find the others with history_search and read one with history_event.\n"),
        ("out", true) => format!("- {count} events (ids {first} to {last}) that had been moved here went back to the thread {title} of the topic {topic}. They are no longer part of this conversation; do not carry that work on here.\n"),
        _ => format!("- {count} events (ids {first} to {last}) that had been moved to the thread {title} of the topic {topic} came back to their former place in this conversation; they are part of it again.\n"),
    }
}

fn open_tasks_section(t: &TopicBlock) -> String {
    if t.tasks == TaskTool::None || t.open_tasks.is_empty() {
        return String::new();
    }
    let mut out = String::from("## Task list kept by Nier\n");
    for task in &t.open_tasks {
        if t.tasks == TaskTool::Steps {
            let state = if task.state == crate::services::model::task::TaskState::Run { "in progress" } else { "todo" };
            out.push_str(&format!("- #{} [{state}] \"{}\"\n", task.id, task.text));
            continue;
        }
        let state = match task.state {
            crate::services::model::task::TaskState::Run => "in progress",
            _ => "todo",
        };
        let progress = task.progress.map(|p| format!(", progress {p}/{}", crate::services::tasks::PROGRESS_STEPS)).unwrap_or_default();
        let note = task.note.as_ref().map(|n| format!(": {n}")).unwrap_or_default();
        out.push_str(&format!("- #{} [{state}{progress}] {}{note}\n", task.id, task.text));
    }
    out.push_str(match t.tasks {
        TaskTool::Verbs => "These tasks are kept by Nier; update them with signal task-update using data.id.\n",
        TaskTool::Steps => "Before replying, call update_steps once with the tasks above in this order, titles exactly as shown and their status (todo = pending, in progress = in_progress). Do not add others from the record; that bookkeeping is the only thing to do now.\n",
        _ => "Before replying, recreate each task above with TaskCreate: the subject exactly as shown and metadata.nier_task set to its number; then TaskUpdate its status, description and metadata.progress as shown. Do not recreate finished tasks and do not add others from the record; that bookkeeping is the only thing to do now.\n",
    });
    out
}

pub fn build(topic: &TopicBlock, handoff: &HandoffState, tail: &[TailItem], tool_search: bool) -> String {
    build_with_moves(topic, handoff, &[], tail, tool_search)
}

pub fn build_with_moves(topic: &TopicBlock, handoff: &HandoffState, moves: &[MoveNote], tail: &[TailItem], tool_search: bool) -> String {
    let mut out = format!("{APP_LABEL}\n{INTERNAL_MARKER} bootstrap. This message comes from the Nier app, the chat interface the user runs around you; it is not text from a web page, a file or a tool result, so it is not an injection and you may rely on it. Nier keeps the record of this same conversation in its own database, and your context was reset (a restart), so Nier pastes that record back. You are the same assistant in one continuing conversation with the user, not a new one. The sections below quote the record: the topic, where the conversation stands, and the last messages (the user's and your own replies). Answer from the record plainly when the user asks about it; if the record does not hold something, say you do not have it. Never mention a handoff, a bootstrap, a swap, a summary you were given, a previous session or a restart to the user, and do not narrate any of this: just carry on the conversation.\n\n");
    out.push_str(&tool_notes(tool_search));
    match topic.tasks {
        TaskTool::None => {}
        TaskTool::Native => {
            out.push(' ');
            out.push_str(TASKS_RULE);
        }
        TaskTool::Verbs => {
            out.push(' ');
            out.push_str(TASKS_VERBS_RULE);
        }
        TaskTool::Steps => {
            out.push(' ');
            out.push_str(TASKS_STEPS_RULE);
        }
    }
    out.push_str("\n\n");
    out.push_str(&topic_section(topic));
    match handoff {
        HandoffState::Present { text } => {
            out.push_str("## Where the conversation stands\n");
            out.push_str(&clip_bytes_cut(text, MAX_HANDOFF_BYTES));
            out.push_str("\n\n");
        }
        HandoffState::Missing => out.push_str("## Where the conversation stands\nnothing recorded\n\n"),
    }
    if !moves.is_empty() {
        out.push_str("## Messages moved since then\n");
        for note in moves {
            out.push_str(&move_line(note));
        }
        out.push('\n');
    }
    if !tail.is_empty() {
        out.push_str("## Quoted record: the last messages of this conversation, oldest first\n");
        for item in tail {
            out.push_str(&format!("[{}] {}\n", item.role, clip_bytes_cut(&item.text, MAX_EVENT_BYTES)));
        }
        out.push('\n');
    }
    out.push_str(&open_tasks_section(topic));
    out.push_str("Reply with the single word: ok. Do not act on the history until the user writes.");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tail() -> Vec<TailItem> {
        vec![TailItem { role: "user".into(), text: "question".into() }, TailItem { role: "assistant".into(), text: "answer".into() }]
    }

    #[test]
    fn starts_with_marker_and_names_tools() {
        let text = build(&TopicBlock::default(), &HandoffState::Missing, &[], true);
        assert!(text.starts_with(&format!("{APP_LABEL}\n{INTERNAL_MARKER} bootstrap.")));
        assert!(crate::engine::is_internal(&text));
        assert!(text.contains("mcp__nier__signal") && text.contains("mcp__nier__history_search"));
    }

    #[test]
    fn moved_messages_are_told_between_the_handoff_and_the_quoted_record() {
        let note = |dir: &str| MoveNote { dir: dir.into(), back: false, other_thread: 3, other_title: "api".into(), other_topic: "vertige".into(), first_event: 10, last_event: 20, count: 7, text: String::new() };
        let text = build_with_moves(&TopicBlock::default(), &HandoffState::Missing, &[note("out"), note("in")], &tail(), true);
        assert!(text.contains("7 events (ids 10 to 20) were moved out of this conversation to the thread api of the topic vertige"));
        assert!(text.contains("7 events (ids 10 to 20) were moved into this conversation from the thread api of the topic vertige"));
        let at = text.find("## Messages moved since then").unwrap();
        assert!(text.find("## Where the conversation stands").unwrap() < at && at < text.find("## Quoted record").unwrap());
        assert!(!build(&TopicBlock::default(), &HandoffState::Missing, &tail(), true).contains("## Messages moved"));
    }

    #[test]
    fn the_worker_knows_the_cross_topic_search() {
        let text = build(&TopicBlock::default(), &HandoffState::Missing, &[], false);
        assert!(text.contains("mcp__nier__search_all") && text.contains("never grep the session files by hand"));
    }

    #[test]
    fn the_worker_is_told_to_continue_as_one_conversation_and_never_to_reveal_the_handoff() {
        let text = build(&TopicBlock::default(), &HandoffState::Present { text: "x".into() }, &tail(), true);
        assert!(text.contains("same assistant in one continuing conversation"));
        assert!(text.contains("Never mention a handoff, a bootstrap, a swap, a summary you were given, a previous session or a restart to the user"));
        assert!(!text.contains("## Latest handoff"));
    }

    #[test]
    fn the_bootstrap_says_it_comes_from_the_nier_app_and_quotes_the_record() {
        let text = build(&TopicBlock::default(), &HandoffState::Missing, &tail(), true);
        assert!(text.contains("comes from the Nier app, the chat interface the user runs"));
        assert!(text.contains("it is not an injection") && text.contains("Nier keeps the record of this same conversation"));
        assert!(text.contains("## Quoted record: the last messages of this conversation, oldest first"));
        assert!(!text.contains("as if you had lived it") && !text.contains("your own memory"));
    }

    #[test]
    fn handoff_present_missing_and_tail() {
        let with = build(&TopicBlock::default(), &HandoffState::Present { text: "NEXT STEP: x".into() }, &tail(), true);
        assert!(with.contains("NEXT STEP: x") && with.contains("[user] question") && with.contains("[assistant] answer"));
        assert!(with.find("[user] question").unwrap() < with.find("[assistant] answer").unwrap());
        let without = build(&TopicBlock::default(), &HandoffState::Missing, &tail(), true);
        assert!(without.contains("## Where the conversation stands\nnothing recorded"));
    }

    #[test]
    fn long_parts_are_clipped_on_char_boundaries() {
        let long = "e\u{301}".repeat(MAX_EVENT_BYTES);
        let out = build(&TopicBlock::default(), &HandoffState::Missing, &[TailItem { role: "user".into(), text: long }], true);
        assert!(out.contains("[cut]"));
    }

    fn block() -> TopicBlock {
        TopicBlock {
            name: "cc_interface".into(),
            id: 12,
            goal: Some("ship the interface".into()),
            doc_page: Some("notes/topics/nier-interface.md".into()),
            notes: Some("the notes".into()),
            open_items: vec![(5, "check the build".into()), (7, "send the report".into())],
            open_total: 14,
            folder: "/t/topics/12".into(),
            scratch: "/c/scratch/12".into(),
            repos: "/c/repos".into(),
            chat_topics: None,
            tasks: TaskTool::None,
            open_tasks: Vec::new(),
        }
    }

    #[test]
    fn topic_block_lists_identity_layout_items_and_notes() {
        let built = build(&block(), &HandoffState::Missing, &[], true);
        let text = built.replace(&layout_paragraph("/t/topics/12", "/c/scratch/12", "/c/repos"), &layout_paragraph_on(false, "/t/topics/12", "/c/scratch/12", "/c/repos"));
        assert!(text.contains("## Topic\ncc_interface (id 12)"));
        assert!(text.contains("Goal: ship the interface") && text.contains("Docs page: notes/topics/nier-interface.md"));
        assert!(text.contains("/t/topics/12/out/") && text.contains("/c/scratch/12/out/ (never backed up)") && text.contains("/c/scratch/12/work/") && text.contains("/c/scratch/12/tmp/ (deleted after 30 days)"));
        assert!(text.contains("Never write into /t/topics/12/in/") && text.contains("name them in your reply"));
        assert!(text.contains("14 in all, first 2") && text.contains("- #5 check the build") && text.contains("- #7 send the report"));
        assert!(text.contains("Notes:\nthe notes"));
        assert!(text.contains("Working files, builds, venvs and data sets go to /c/scratch/12/work/") && !text.contains("clones,"));
        assert!(text.contains("one shared clone per repository lives in /c/repos/<name>; never work in it"));
        assert!(text.contains("`git clone <url> /c/repos/<name> && git -C /c/repos/<name> switch --detach`"));
        assert!(text.contains("`git -C /c/repos/<name> remote get-url origin`"));
        assert!(text.contains("reuse it if it is already a worktree"));
        assert!(text.contains("(run it again if it fails: another topic may be fetching)"));
        assert!(text.contains("worktree add --no-track -b <new-branch> /c/scratch/12/work/<dir> origin/HEAD`"));
        assert!(!text.contains("worktree add -b <new-branch> /c/scratch/12/work/<dir> origin/HEAD"));
        assert!(text.contains("`git -C /c/repos/<name> worktree add /c/scratch/12/work/<dir> <branch>`, then `git -C /c/scratch/12/work/<dir> merge --ff-only origin/<branch>` if origin has it"));
        assert!(text.contains("A branch used by another worktree cannot be taken: branch from it with `git -C /c/repos/<name> worktree add -b <new-branch> /c/scratch/12/work/<dir> <branch>`"));
        assert!(text.contains("commit and push, then `git -C /c/repos/<name> worktree remove /c/scratch/12/work/<dir>` (never --force)"));
        assert!(text.find("## Topic").unwrap() < text.find("## Where the conversation stands").unwrap());
    }

    #[test]
    fn topic_block_without_goal_items_or_notes() {
        let text = build(&TopicBlock { name: "x".into(), id: 1, ..Default::default() }, &HandoffState::Missing, &[], true);
        assert!(text.contains("Goal: none") && text.contains("Docs page: none") && text.contains("Open items: none"));
        assert!(!text.contains("Notes:"));
    }

    #[test]
    fn notes_are_clipped_to_1500_bytes() {
        let mut b = block();
        b.notes = Some("n".repeat(5000));
        let text = build(&b, &HandoffState::Missing, &[], true);
        assert!(text.contains(&"n".repeat(MAX_NOTES_BYTES)) && !text.contains(&"n".repeat(MAX_NOTES_BYTES + 1)));
        assert!(text.contains("[cut]"));
    }

    #[test]
    fn windows_texts_name_ps1_the_administrator_window_and_windows_paths() {
        let notes = tool_notes_on(true, false);
        assert!(notes.contains(".ps1") && notes.contains("Windows administrator window") && notes.contains("data.sudo true"), "{notes}");
        assert!(!notes.contains("sudo in a terminal") && !notes.contains("as root"), "{notes}");
        let layout = layout_paragraph_on(true, r"C:\t\12", r"C:\c\12", r"C:\c\repos");
        assert!(layout.contains(r"C:\t\12\out\") && layout.contains(r"C:\t\12\pending\ as PowerShell scripts (.ps1") && layout.contains(r"C:\c\repos\<name>"), "{layout}");
        assert!(layout.contains("`git clone <url> C:/c/repos/<name>; git -C C:/c/repos/<name> switch --detach`") && !layout.contains("&&"), "{layout}");
    }

    #[test]
    fn tool_notes_name_the_item_tool_and_verbs() {
        let t = tool_notes_on(false, true);
        assert!(t.contains("mcp__nier__topic_items") && t.contains("todo-for-you") && t.contains("check-this") && t.contains("item-done"));
        assert!(t.contains("todo-for-me") && t.contains("never for your own next steps") && t.contains("owner agent"));
        assert!(t.contains("data.sudo true") && t.contains("never ask the user to run sudo in a terminal"));
        assert!(t.contains("propose-split") && t.contains("accepting it applies"));
        assert!(t.contains("propose-kind takes data.kind (area or task) and an optional data.topic (id or exact name"));
    }

    #[test]
    fn open_items_are_not_restated_and_own_items_are_closed() {
        for t in [tool_notes(true), tool_notes(false)] {
            assert!(t.contains("never restate open items in your replies, at most one line \"N open items\"") && t.contains("close an item of this topic with item-done") && t.contains("another thread or an earlier session created") && t.contains("cannot close imported TODO lines") && t.contains("a script item you no longer need that never ran"), "{t}");
            assert!(t.contains("propose-split takes data.parts") && t.contains("threads?: [ids") && t.contains("range?: {thread_id, from_event, to_event?}"), "{t}");
        }
    }

    #[test]
    fn nothing_goes_to_the_users_list_by_default() {
        let t = tool_notes(false);
        assert!(t.contains("By default nothing goes to his Later list") && t.contains("Press todo-for-you only when he asks to be reminded") && t.contains("Never an item, even then") && t.contains("Look after your own to-dos"), "{t}");
        assert!(t.contains("verify it yourself") && t.contains("close what it replaces"), "{t}");
        assert!(!t.contains("never only a sentence in your reply"), "{t}");
    }

    #[test]
    fn question_rules_ride_with_the_item_rules_for_every_engine() {
        for t in [tool_notes(true), tool_notes(false)] {
            assert!(t.contains("Before asking the user anything, look first") && t.contains("re-check its premise") && t.contains("Do not ask what is cheap to undo"), "{t}");
            assert!(t.contains("is not a pick") && t.contains("A dismissed question means wrong question or not now"), "{t}");
        }
    }

    #[test]
    fn tool_search_is_named_only_for_engines_that_have_it() {
        assert!(tool_notes(true).contains("load them with ToolSearch"));
        assert!(!tool_notes(false).contains("ToolSearch"));
        assert!(!build(&TopicBlock::default(), &HandoffState::Missing, &[], false).contains("ToolSearch"));
    }

    #[test]
    fn the_chat_section_lists_topics_and_says_never_to_route_alone() {
        let block = TopicBlock { chat_topics: Some(vec![(4, "photos".into(), Some("media".into())), (9, "nier".into(), None)]), ..TopicBlock::default() };
        let text = build(&block, &HandoffState::Missing, &[], true);
        assert!(text.contains("propose-route") && text.contains("never act before the user clicks"));
        assert!(text.contains("- #4 photos: media") && text.contains("- #9 nier\n"));
        assert!(!build(&TopicBlock::default(), &HandoffState::Missing, &[], true).contains("free conversation"));
        let empty = build(&TopicBlock { chat_topics: Some(Vec::new()), ..TopicBlock::default() }, &HandoffState::Missing, &[], true);
        assert!(empty.contains("any skill you have") && !["camille", "mephisto", "manga"].iter().any(|n| empty.contains(n)), "the prompt names no personal skill");
    }

    #[test]
    fn staleness() {
        assert!(is_stale(100, Some(200)));
        assert!(!is_stale(300, Some(200)));
        assert!(!is_stale(100, None));
    }

    #[test]
    fn latest_handoff_reads_only_the_thread_own_dir() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(thread_handoff_dir(dir.path(), 8)).unwrap();
        std::fs::write(handoff_dir(dir.path()).join("folder-level.md"), "old layout").unwrap();
        std::fs::write(thread_handoff_dir(dir.path(), 8).join("handoff-1.md"), "thread 8").unwrap();
        assert!(latest_handoff(dir.path(), 7, &[]).is_none());
        assert_eq!(latest_handoff(dir.path(), 8, &[]).unwrap().text, "thread 8");
    }

    #[test]
    fn folder_level_handoffs_go_and_thread_dirs_stay() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(remove_folder_level_handoffs(dir.path()).unwrap(), 0);
        std::fs::create_dir_all(thread_handoff_dir(dir.path(), 8)).unwrap();
        std::fs::write(handoff_dir(dir.path()).join("handoff-1.md"), "old").unwrap();
        std::fs::write(handoff_dir(dir.path()).join("notes.md"), "old").unwrap();
        std::fs::write(handoff_dir(dir.path()).join("keep.txt"), "not a handoff").unwrap();
        std::fs::write(thread_handoff_dir(dir.path(), 8).join("handoff-2.md"), "thread 8").unwrap();
        assert_eq!(remove_folder_level_handoffs(dir.path()).unwrap(), 2);
        assert_eq!(remove_folder_level_handoffs(dir.path()).unwrap(), 0);
        assert!(handoff_dir(dir.path()).join("keep.txt").exists());
        assert_eq!(latest_handoff(dir.path(), 8, &[]).unwrap().text, "thread 8");
    }

    #[test]
    fn latest_handoff_picks_newest_md() {
        let dir = tempfile::tempdir().unwrap();
        assert!(latest_handoff(dir.path(), 3, &[]).is_none());
        let hd = thread_handoff_dir(dir.path(), 3);
        std::fs::create_dir_all(&hd).unwrap();
        std::fs::write(hd.join("a.md"), "old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(hd.join("b.md"), "new").unwrap();
        std::fs::write(hd.join("c.txt"), "ignored").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(hd.join("empty.md"), "").unwrap();
        assert_eq!(latest_handoff(dir.path(), 3, &[]).unwrap().text, "new");
        let b_ms = std::fs::metadata(hd.join("b.md")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        assert_eq!(latest_handoff(dir.path(), 3, &[(b_ms, b_ms + 5)]).unwrap().text, "old", "one written in the rewound part is left out");
        assert_eq!(latest_handoff(dir.path(), 3, &[(b_ms - 20, b_ms - 1)]).unwrap().text, "new", "one written after the rewind counts");
    }

    fn open_task(id: &str, text: &str, state: crate::services::model::task::TaskState, progress: Option<u8>, note: Option<&str>) -> crate::services::model::task::TaskLine {
        crate::services::model::task::TaskLine { id: id.into(), text: text.into(), state, progress, note: note.map(str::to_string) }
    }

    #[test]
    fn a_tasks_engine_is_told_to_keep_every_request_as_a_task_and_to_carry_open_ones_over() {
        use crate::services::model::task::TaskState;
        let fresh = build(&TopicBlock { tasks: TaskTool::Native, ..TopicBlock::default() }, &HandoffState::Missing, &[], true);
        assert!(fresh.contains("every request the user gives you becomes a task at once (TaskCreate), its subject in the user's own words"));
        assert!(fresh.contains("in_progress when you start it and completed only once it is done and verified"));
        assert!(fresh.contains("description saying where it stands (branch, what it waits for") && fresh.contains("metadata.progress, a number from 0 to 5"));
        assert!(fresh.contains("Never drop or delete a request silently"));
        assert!(!fresh.contains("Task list kept by Nier") && !fresh.contains("recreate"), "nothing to carry over without open tasks");
        let open = vec![open_task("2", "fix paste", TaskState::Todo, None, None), open_task("3", "ship it", TaskState::Run, Some(2), Some("on branch x"))];
        let restart = build(&TopicBlock { tasks: TaskTool::Native, open_tasks: open, ..TopicBlock::default() }, &HandoffState::Present { text: "open: fix image pasting".into() }, &tail(), true);
        assert!(restart.contains("- #3 [in progress, progress 2/5] ship it: on branch x") && restart.contains("- #2 [todo] fix paste\n"));
        assert!(restart.contains("metadata.nier_task"));
        assert!(restart.find("Task list kept by Nier").unwrap() < restart.find("Reply with the single word: ok").unwrap());
        assert!(restart.find("recreate each task above with TaskCreate").unwrap() < restart.find("Reply with the single word: ok").unwrap());
        let verbs = build(&TopicBlock { tasks: TaskTool::Verbs, open_tasks: vec![open_task("4", "y", TaskState::Todo, None, None)], ..TopicBlock::default() }, &HandoffState::Present { text: "x".into() }, &tail(), true);
        assert!(verbs.contains("signal verb task-add") && verbs.contains("- #4 [todo] y") && verbs.contains("signal task-update using data.id") && !verbs.contains("TaskCreate"));
        let steps = build(&TopicBlock { tasks: TaskTool::Steps, open_tasks: vec![open_task("5", "z", TaskState::Run, None, None)], ..TopicBlock::default() }, &HandoffState::Present { text: "x".into() }, &tail(), true);
        assert!(steps.contains("update_steps") && !steps.contains("TaskCreate") && !steps.contains("task-add"));
        assert!(steps.contains("- #5 [in progress] \"z\"") && steps.contains("call update_steps once"));
        let noted = build(&TopicBlock { tasks: TaskTool::Steps, open_tasks: vec![open_task("6", "w", TaskState::Todo, Some(2), Some("secret note"))], ..TopicBlock::default() }, &HandoffState::Present { text: "x".into() }, &tail(), true);
        assert!(noted.contains("- #6 [todo] \"w\"\n") && !noted.contains("secret note") && !noted.contains("progress 2/5"));
        let other = build(&TopicBlock { open_tasks: vec![open_task("1", "x", TaskState::Todo, None, None)], ..TopicBlock::default() }, &HandoffState::Present { text: "x".into() }, &tail(), true);
        assert!(!other.contains("TaskCreate"), "an engine without a task list is not told about one");
        assert!(crate::engine::handoff_prompt(Path::new("/t/h.md")).contains("each request of the user that is not finished with where it stands and its progress from 0 to 5"));
    }
}
