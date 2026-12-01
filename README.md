# nier-interface

Nier: talk to topics, not to Claude windows. A backend runs engine workers (interactive Claude
Code in tmux first) per topic and keeps one continuous conversation per thread. Decisions and
state: 9s `topics/nier-interface.md`. Stage 1 plan: `~/claude/issues/cc_interface/plan.md`.

## Build, run, test

- `cargo test` (all tests use temp directories, a fake engine and fake tmux; no real claude).
- `cargo run -p nier -- serve`: HTTP on `127.0.0.1:7340`, internal unix socket
  `$XDG_RUNTIME_DIR/nier/nier.sock`, data in `~/.local/share/nier/nier.db`.
- `UPDATE_API_YAML=1 cargo test -p nier --test api_yaml` regenerates `api.yaml` (the client
  codes against it); `UPDATE_API_AGENT_YAML=1 cargo test -p nier --test api_agent_yaml` regenerates `api-agent.yaml`.
- Subcommands: `nier serve`, `nier mcp` (stdio MCP server given to workers),
  `nier hook permission` (Claude Code `PermissionRequest` hook), `nier agent-key create <name> --scope read|write [--file PATH] [--force] | list | revoke <name>` (direct DB; default file `~/.config/nier/agent-key`, 0600, refuses to overwrite without `--force`, prints only the path).
  `nier open <name> [--create]
  [--print-path]` and `nier topics [--needs-you]` (call the web routes with the client token; `open` exits 3
  when the topic has a warm worker), `nier migrate [--dry-run] [--only <topic>]`, `nier migrate trust
  [--dry-run]`, `nier migrate docs [--dry-run] <repo>...` (old issue folders to topic folders; stop the
  service first; use cases `docs/use-cases/migrate.md`).

## Deploy

`deploy/nier.service` is the user unit, installed on mikaela with `cargo build --release -p nier && systemctl --user link $PWD/deploy/nier.service && systemctl --user enable --now nier.service`; after a new build, `systemctl --user restart nier`. Env: `NIER_TOPICS` (topic folders, default `~/.local/share/nier/topics`, backed up), `NIER_SCRATCH` (per-topic scratch `work/ tmp/ out/`, default `~/.cache/nier/topics`, never backed up), `NIER_LEGACY_ISSUES` (old issue folders, default `~/claude/issues`, read only by migrate), `NIER_TODO_OWNER` (whose TODO the import takes, default `$USER`, `work` for the work user's own instance), `NIER_DOCS_REPOS` (colon list of docs repos the import reads). Data `~/.local/share/nier` is in the backup (dotfiles `backup/tiers.txt`, essential); Ciel app `nier` (rom). `KillMode=process` keeps the tmux workers alive when the service restarts; `nier serve` re-attaches them. `nier serve` binds its port before anything else, so a second one on the same port exits without touching workers. Secrets stay outside: the Ciel DSN in `~/.config/nier/ciel-dsn`, the aether key in `~/.config/aether/key`, the client token in `~/.local/state/nier/client-token`.

## Architecture

- **Parts**
  - `crates/nier/src/http/`: browser routes (parse, call one service function, map the result).
  - `crates/nier/src/http/agent/`: agent routes under `/api/agent/*` (Bearer key, tag `agent`), thin handlers over the same services.
  - `crates/nier/src/internal/`: unix-socket routes for workers (button, permission, history).
  - `crates/nier/src/services/`: every rule and write (topics, conversation, workers, bootstrap,
    pending, buttons, bugs, auth, retention, todo_import, migrate).
  - `crates/nier/src/cli/`: handlers of `nier mcp`, `hook`, `open`, `topics`, `migrate`.
  - `crates/nier/src/engine/`: the `Engine` trait, the Claude Code adapter (tmux, transcript
    tail), the pi adapter, parse-only Codex transcripts (`engine/codex`) and a scripted fake
    engine for tests.
  - `crates/nier/src/db/`: SQL only (sqlx, SQLite), migrations in `crates/nier/migrations/`.
  - `client/`: the desktop client; `frontend/`: web build later.
- **Data**: `nier.db` (SQLite WAL) owns the conversation (events, FTS5 search), topics, threads,
  workers, pending questions and permissions, sessions, bug fingerprints, `transcripts` (one row per Claude Code, pi or Codex session file, linked to a topic and thread). Each topic has a folder
  `<topics_dir>/<id>` (`in out pending handoffs`, the files exchanged with the user, backed up) and a scratch area `<scratch_dir>/<id>` (`work tmp out`: builds, throwaway files, large outputs; never backed up); both owned by `services/topic_files.rs`;
  `topics.goal/notes/doc_page` replace the folder README; `topic_folders` keeps every path a topic
  ever had.
- **Talks to**: `claude` workers in tmux sessions `nier-*` (transcripts under
  `~/.claude/projects`), Ciel (Sign in with Ciel, bug reports through the Sentry protocol).
- **Runs on**: mikaela, user service `nier.service`.

## Conventions

- Layers: `sqlx` appears only under `src/db/` (test `tests/layers.rs` fails otherwise); handlers
  hold no SQL and no rules.
- Topic folders are named by topic id and created by Nier only (`topics::create`); a rename moves nothing. Paths into a topic go through `topic_files::resolve`, which takes the prefixes `in out pending handoffs` (topic folder) and `work tmp scratch-out` (scratch) and nothing else (no absolute, no `..`, no hidden first segment, no symlink leaving its area); the files list route takes `dir=in|out|pending|work|scratch-out|outputs` and marks each entry `backed_up`; `in/` is written by the upload route only (the bootstrap tells the agent not to write there). Use cases: `docs/use-cases/topic-files.md`.
- The conversation is never shown with internal events (bootstrap, handoff turns): `events.internal`.
- Only a person answers pending items: a request with a worker token reaching `/api` is refused and
  reported as bug `AnswerFromWorker`. Same-user processes cannot be fully kept out; the nier guard
  rule plus that bug are the defence.
- Input to a worker goes only through tmux `load-buffer` + `paste-buffer -p` + Enter; the one bare
  key is Escape for a user interrupt.
- Auth on `/api` (except `/api/health`, `/auth/ciel`): header `X-Nier-Client: <token>` (token in `~/.local/state/nier/client-token`, 0600, created by `nier serve`) or the `nier_session` cookie from Sign in with Ciel (`/auth/ciel?code=`, Ciel app `nier`, user `rom` only). Internal socket routes use `X-Nier-Worker` and are not in `api.yaml`.
- Bugs (`services/bugs.rs`, `BugKind`): each kind has a fingerprint, repeats are counted in `bugs` and sent to Ciel at most once an hour per fingerprint (Sentry protocol, DSN in `~/.config/nier/ciel-dsn`; without it bugs go to the log).
- Upkeep (`services/upkeep.rs`, daily): retention (`services/retention.rs`) deletes each top-level entry of the scratch `tmp/` whose newest mtime (recursive) is over 30 days old, and everything in `tmp/` of archived topics (archiving empties it at once); the large-file net (`services/large_files.rs`, `large_file_bytes` 50 MB) moves any regular file that size or more out of a topic folder (not `in/`, not `.claude/` `.pi/`) to scratch (`out/` to `scratch-out/`, else `work/<same path>`) and never overwrites; culled cleanup (`services/culled_cleanup.rs`) deletes the raw session files of rows culled 30 days ago or more, only under the engine roots. None follows symlinks; `POST /api/upkeep/retention`, `/large` and `/culled` default to a dry run, and `/culled` reports counts and bytes only. Merge and thread_of move scratch `work/` and `out/` too, under `from-<id>/`.
- Items (`items` table) hold everything the user must act on: mirrors of pending questions and permissions, button-made items, scripts, and TODO lines imported once from the docs repos (`services/todo_import.rs`: `## Open` and `## Checks` of `topics/*` and `machines/*` pages, and the hand part of `TODO.md`; file and line kept as provenance only). Nothing is ever written back to a docs repo: closing an item changes the DB only, and the sync loop is gone. The import (`POST /api/todo/import {dry_run=true, map}`) is idempotent through `(source_file, source_text)` over every item state, so a closed item is not re-created while its line still stands in a page; it adopts earlier mirrored items that have no topic. It is owner-aware: `todo_owner` (`NIER_TODO_OWNER`, default `$USER`, fallback `rom`): owner `work` takes only `owner: work` pages and `work:` hand lines (prefix stripped); any other owner takes `owner: rom|shared` and ownerless pages and hand lines not starting `work:`; the rest are listed as `skipped_other_owner`. The General topic is found or made by `topics::general`. Agents list their topic's open later/check items with the MCP tool `topic_items` (`GET /internal/items`) and close one with the button verb `item-done` (own topic, later/check only, else 400). Non-blocking choices wait in the topic's outbox and go to the agent as one `results` event with the next user message (or "Send now"); blocking ones go at once. Use cases: `docs/use-cases/todo.md`.
- Scripts run only from an item's run route: absolute path, no shell, log beside the script, never sudo without a running polkit authentication agent.
- Warming (policy B, `services/warming.rs`): no warming under 50k context tokens; 50k to 200k warms until 2 h idle, over 200k until 5 h idle (1 h cache TTL plus 1 h or 4 h of warming), ceiling 8 h; one request file to the keepalive-fork mod per 55 min, never later than 58 min after the last call (a cache that may have expired is left cold, a warm-up there would pay a full rebuild); nothing at 90% of the 5 h or 7 d window; every warm-up is recorded in `warmups` with its session id.
- Stats come from aether's agent routes (`/api/agent/ledger`, `/api/agent/usage/sessions`), grouped by topic through Nier's worker session ids; the warm-up share of a session's points is estimated from token weights.
- Upkeep: with `NIER_SORT_WEEKLY=1` the server runs a weekly sort (`/api/sort/weekly` does it on demand): topics done for 60+ days get an archive proposal, near-duplicate names a merge proposal (newer into older), and folders never sorted since the last accepted run go to one worker run; proposals already made are not repeated. `nier dev root-test <topic>` makes a blocking sudo script item (`pending/root-test.sh`, `id -u`) to check the polkit dialog.
- Migrate (`services/migrate.rs` and `migrate/`, docs `docs/use-cases/migrate.md`): `nier migrate` refuses unless the service, workers, `nier-*` tmux sessions and processes with a cwd in `legacy_issues_dir` are gone (`ProcessLister` trait, `/proc` in the real one), moves entry by entry (renames only, same filesystem, scratch included: the preflight checks `st_dev`; everything not exchanged with the user goes to scratch `work/`, the sort topic and the README file to scratch `tmp/`, files of 50 MB or more in `out/` to scratch `out/`), prints only top-level names, and is idempotent. `NIER_CLAUDE_JSON` points at the file that gets the trust key for `topics_dir`. `nier migrate docs` rewrites paths through the `legacy`/`orphan` rows of `topic_folders`, never commits.
- Session sort (`services/sort_sessions.rs`, docs `docs/use-cases/session-sort.md`): `POST /api/sort/sessions/propose` starts a run of kind `sessions` over the `unsorted` terminal transcripts, grouped by git top-level of the start cwd (`home`, `scratch`, else the cwd); inputs are files in the scratch topic's `tmp/inputs`, private and job rows never in them. The worker presses `propose-session-sort` (`{group, action: attach_session|new_topic|cull, target, sessions?, state?}`); the proposal is a `sort_proposals` row with `subject = session_group`. Accept applies through `transcript_change` and `topics::create` and records `sort_applied` rows (undo detaches or restores). `POST /api/sort/accept-all {run_id?, dry_run=true}` applies all pending proposals, one result line each. Agent twins: `/api/agent/sort/sessions/propose`, `/api/agent/sort/accept-all`; workflow `session-sort` in the agent spec. The topic sort reads first user messages from the `transcripts` table.
- Transcripts (`services/transcripts.rs`, docs `docs/use-cases/history.md`): a row is keyed by `(engine, session_id, agent_id)`, `path` is only where the file is now. The scan (every 10 minutes in `serve`, `POST /api/transcripts/scan`) refuses to run without `~/.config/nier/private-paths.txt` (`NIER_PRIVATE_PATHS`; fail closed), links by the longest `topic_folders` prefix of the start cwd, and imports only `linked` sessions Nier did not run itself (`origin = terminal`), read-only, from `imported_offset`, never files changed in the last 10 minutes. Everything entering the database from a transcript or a live worker passes `services/redact.rs` (listed paths in both `~/x` and `$HOME/x` forms: tool inputs and results replaced by `[private]`, text tokens containing a path replaced; state `private` is no longer assigned and old rows are classified again), so sort inputs only ever read redacted fields. Imported events carry `events.transcript_id`: every live-conversation query filters `transcript_id IS NULL`, search does not.
- Agent API (nier guidelines `agent-api.md`): `/api/agent/*` takes `Authorization: Bearer <key>` (keys in `agent_keys`, stored as sha256, scope read or write, made with `nier agent-key`), sits outside `require_person`, and answers errors as `{"error","hint"}` (409 on a partial topic name lists `candidates`). Destructive routes (rename, archive, merge, move, sort propose, accept, undo) default to `dry_run: true`; a write with `dry_run: false`, and its failures, go to `agent_writes` (`GET /api/agent-writes`). Topic changes live only in `services/topic_change.rs` (web accept and agent routes call it); each applied change is a `sort_applied` row with the state before and after, and `POST /api/sort/applied/{id}/undo` (agents: `/api/agent/undo/{id}`) replays it, refused while a later change on the same topic stands. No agent route answers pending items or runs scripts; agents close or reopen only `later` and `check` items (other kinds 403). `GET /api/agent` answers the plain agent-spec format (app, about, auth, rules, routes, workflows; same as Mephisto) generated from the `agent`-tagged routes (method, path, params, body fields) plus the notes table, meanings and workflows in `services/agent_spec.rs`; `api-agent.yaml` is its committed copy and a test fails on a difference. Every agent write route accepts an optional `dry_run` (the shared client sends it on every non-GET call); on the non-destructive ones (topic create and info, item create, close, reopen, refuse) `true` answers `changed: false` with a plan and writes nothing, default false. A 5xx on an agent route is bug `AgentRouteFailed`.
- `api.yaml` is generated by utoipa; a test fails when the committed file differs.
- Times are unix milliseconds (UTC).
