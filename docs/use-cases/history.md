# History: earlier sessions of a topic

## User stories

- As rom, I want every Claude Code, pi and Codex session I ever ran in a topic's folder to show
  under that topic as read-only "Earlier sessions", so that I find what was said without opening
  old windows.
- As rom, I want sessions started outside Nier linked by the folder they started in, even when the
  topic's folder moved, so that history survives the folder migration.
- As rom, I want empty, aborted and housekeeping sessions left out, so that the history is not
  noise.
- As rom, I want sessions that touch private paths kept but censored, so that I keep their history
  and private data still stays out of the database.
- As rom, I want history_search to find words said in earlier sessions, so that one search covers
  everything.
- As an agent, I want a scan that reports what it found and what is still unsorted, so that I can
  sort the rest.
- As rom, I want one search across all my conversations from the topic search box, so that I find
  where something was said without knowing the topic.
- As an agent, I want the same search as a tool (`search_all`), so that "where is the conversation
  about X" gets an answer instead of a grep through the session files.

## Rules in force

- A transcript row is keyed by (engine, session id, agent id); the file path is only where the
  file is now and is refreshed by each scan.
- A session is linked by its start cwd: the longest known folder of a topic (old issue path, new
  topic path, subfolders) wins; the legacy issues folder itself links to General.
- The private paths file must exist: without it the scan refuses to run.
- Redaction (`services/redact.rs`, rom 2026-12-01): every text that enters the database from a
  transcript or from a live worker is censored by byte matching on the listed paths, in both forms
  (`~/x` and `$HOME/x`), with no model and nothing of the original kept or logged. A tool call input
  or tool result containing a path becomes `[private]` as a whole; in user and assistant text, each
  whitespace-delimited token containing a path becomes `[private]`; titles and `first_user` follow
  the text rule. Redacted events still go to search, with the redacted text. Without the file the
  live ingestion redacts nothing and logs once.
- Only `linked` rows that Nier did not run itself (`origin = terminal`) are imported; imported
  events never appear in the live conversation.
- A file changed in the last 10 minutes waits for the next scan.

## Use cases

Actor for all: the scan task (every 10 minutes in `serve`) or a person calling
`POST /api/transcripts/scan`. Precondition: the private paths file exists.

- UC-history-1 Link by start folder. Trigger: scan. A Claude Code session whose first cwd is an old
  issue folder. Result: its row is `linked` to the topic that owns that folder in `topic_folders`,
  also after the topic's current folder changed (the old path is a `legacy` row).
- UC-history-2 Start cwd wins. A session that started in a topic folder and later `cd`ed elsewhere
  (a subfolder, another topic, a private path in later lines excepted) stays with the topic of its
  start folder; a start cwd below a topic folder (`cc_interface/spike/work`) links to that topic.
- UC-history-3 Incremental import. Main scenario: scan imports a linked terminal session once.
  Alternatives: a second scan adds nothing (no duplicate events, dedupe by source uuid); lines
  appended later import only the new lines (from `imported_offset`); a file modified less than 10
  minutes ago is not imported yet. Failure: a half-written last line is left for the next scan.
- UC-history-4 Auto-cull. Sessions with no user text or under 1 KB (`empty`), one user text and no
  assistant text (`aborted`), first user text starting `[nier-internal]` or `[cache-keepalive]`
  (after the `<nier-app>` label when there is one; `internal`) become `culled` with the reason and are not imported. An automatic cull only hides the
  session: `culled_by` stays empty and its raw files are never deleted (UC-history-11).
- UC-history-4b Mirrors. `agent-resume.py` (nier tools) copies every Claude Code session into pi's
  session dir and every pi session into Claude Code's, with a fixed id and a first user text
  starting `[This conversation was continued from Claude Code session ` or `... from pi session `.
  A session is a mirror when its path is a key of `agent-resume/mirrors.json`
  (`NIER_AGENT_RESUME_MIRRORS`, default `$XDG_STATE_HOME/agent-resume/mirrors.json`) or its first user
  text starts with that marker. Main: an untouched mirror becomes `culled` with reason `mirror` and
  imports nothing. Alternative: a mirror continued in its tool (a message line whose timestamp
  differs from the seed's, which all share one) is classified like a normal session and imports
  only the lines from that one on (`transcripts.mirror_seed_end`, also where a manual attach
  restarts). Existing rows are classified again on the next scan: a linked mirror loses its imported
  events and becomes culled `mirror` (an applied record `cull_session`, undoable), a linked continued
  one keeps only the post-seed events (applied record `trim_mirror`, not undoable). A culled
  mirror that grows is judged again. Culled cleanup never deletes the files of reason `mirror`.
- UC-history-5 Redaction. A session that touches a listed private path is classified and linked like
  any other and imported with the redaction rules above; the scan report counts `redacted_events`.
  A live Nier worker event is redacted the same way when stored, while the engine still receives the
  raw text. A row in the old state `private` is classified again on the next scan and imported from
  offset 0. Failure: the private paths file is missing:
  the scan answers an error and changes nothing.
- UC-history-6 Other engines and subagents. pi sessions (first line `session` with `cwd`) and Codex
  sessions (`session_meta.payload.cwd`) link by their cwd like Claude Code ones. A subagent
  transcript row has the parent session's state and topic.
- UC-history-7 Search versus live. The live conversation route never returns imported events;
  `GET /api/search` finds their text.
- UC-history-8 (e2e, client step) The topic view folds "Earlier sessions"; opening one shows its
  messages read-only.
- UC-history-9 Jobs. A session whose start cwd is inside a folder holding `.job` becomes `job` and is
  never read into events.
- UC-history-10 Unsorted. A session with no matching folder stays `unsorted`; the scan report counts
  the groups so the sort can propose a topic.
- UC-history-11 Sessions a person culled lose their raw files. Setting a row `culled` sets `culled_at`
  (migration 0012 backfilled the rows already culled); un-culling clears it and `culled_by`. A cull
  through `transcript_change::cull_many` records who decided in `culled_by`: `agent` when the actor is
  an agent key (`agent:<name>`, a direct cull or an agent accepting a sort proposal), else `person`
  (the person accepting a sort proposal); the scan's automatic culls leave it empty (migration 0026
  filled it from the applied `cull_session` records). Trigger: the daily
  task or `POST /api/upkeep/culled {dry_run=true}`. Main: a culled main row with `culled_by = person`,
  `culled_at` 30 days old or more and `raw_deleted` empty has its raw files deleted and `raw_deleted` set (its subagent
  rows follow): claude-code the `.jsonl` and the sibling `<session>/` directory (subagents,
  tool-results) under `claude_projects_dir`; pi the `.jsonl` under `pi_sessions_dir`; codex the file
  under one of `codex_sessions_dirs`. Symlinks are never followed and nothing outside those roots is
  deleted. Rows culled automatically or by an agent keep their files on disk (still hidden). The
  report holds counts and bytes (`sessions`, `files`, `bytes`, `skipped`), never paths.
  Failure: undo of a cull whose raw files are deleted answers 409 with a hint.
- UC-history-12 (e2e, client step) A terminal session still in progress shows why it is empty.
  Trigger: the topic's "Earlier sessions" lists a linked terminal session with user messages and no
  imported events (the scan skips files changed in the last 10 minutes). Main: `GET
  /api/threads/{id}/history` marks the entry `import_state` `settling` (file changed within
  `SETTLE_MS`, with `last_change` and `settles_at`) or `queued` (quiet, waiting for the next
  scan); opening it shows "Running in a terminal, shown here once it has been quiet for 10
  minutes. Last changed 4m ago." instead of an empty view. Imported and Nier-run sessions are `done`.
- UC-history-13 Search in all conversations (`GET /api/search/all?q=&limit=`, agent twin `GET
  /api/agent/search`, worker tool `search_all` through `/internal/search-all`;
  `conversation::search_all`). Every topic except private ones (`topics.private`); sessions in state
  `private` or `culled`, internal and rewound messages are never returned. Each word matches as a
  word prefix (`"word"*` in the events FTS, `LIKE` for names and titles). Order: topics whose name and
  goal hold every word, then main sessions whose title or first user messages hold them (Nier's own
  pasted bootstraps, `<...>` and `[nier-internal]`, left out), both newest first, then messages by
  FTS rank then newest, one per thread and snippet (resumed sessions repeat messages). Each hit
  carries topic and thread (id, name, title), date, snippet, event id, transcript id and `archived`
  (thread or topic archived). Default 20, at most 100; under 2 characters answers nothing. In the
  switcher (Ctrl+K), text that fuzzy-matches no topic name adds "Search in all conversations"
  below the topics (`logic/searchAll.ts`, 200 ms debounce); Enter or a click on a hit opens the
  thread with the message outlined and scrolled to (older live pages loaded until it is there), or
  for an earlier session opens "Earlier sessions" and that session, paging until the message is
  loaded; a session hit outlines the session, a topic hit opens the topic. e2e
  `UC-search-all-1..3`.
