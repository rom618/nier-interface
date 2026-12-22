# Agent API, keys, write log, undo

Rules: nier guidelines `agent-api.md`.

## User stories

- As rom, I want agents to sort and tidy topics and TODO items through routes made for them, so
  that they never touch the database, the folders or the web UI.
- As rom, I want every agent change recorded with who did it and what it did, so that I can see
  it on a screen and in Ciel.
- As rom, I want to undo any applied change (mine from the Sort screen or an agent's), so that a
  wrong merge, rename or archive costs one click.
- As an agent, I want a spec I can read first, dry runs by default and clear errors with a hint,
  so that I never guess an id or change something by accident.
- As rom, I want agents kept away from pending questions, permissions, decisions and scripts, so
  that a person always answers them.

## Use cases

Actors: rom (web), an agent with a key (scope read or write), the CLI `nier agent-key`.

- UC-agent-1 Keys. Trigger: a call to `/api/agent/*`. No key: 401. Unknown or revoked key: 401. A
  read key on a write route: 403. The answer is `{"error","hint"}`.
- UC-agent-2 Dry run. Trigger: a destructive write route (rename, archive, merge, move, sort
  propose, accept, undo) without `dry_run: false`. Result: the plan is answered and nothing
  changes. A typo in a field name is a 400, not an ignored field.
- UC-agent-3 Write log. Trigger: a write with `dry_run: false` (or a route with no dry run).
  Result: one row in `agent_writes` with time, key name, route, status, summary and, when a
  change was applied, the `sort_applied` id; failures are logged too. Rom reads it at
  `GET /api/agent-writes`.
- UC-agent-4 Absent on purpose. Trigger: an agent tries to answer a pending item, a question, a
  permission, a decision or a proposal item, or to run a script. Result: no route exists (404 or
  405). Closing a script item that ran, or any kind except later, check and a script that never ran, is refused.
- UC-agent-5 Names. Trigger: a topic given by name. Exact id or name wins; a partial or
  case-clashing name answers 409 with the candidates and is never guessed.
- UC-agent-6 Spec. Trigger: `GET /api/agent`. Result: the plain agent spec (`app`, `about`, `auth`,
  `rules`, `routes` with id, method, path, does, when, params, body, destructive, answer and
  errors, `workflows`) that `agent-client.py` prints; it equals the committed `api-agent.yaml`.
  Every write route takes an optional `dry_run`; on the non-destructive ones `true` answers
  `changed: false` with a plan line and writes and logs nothing.
- UC-agent-7 CLI keys. Trigger: `nier agent-key create <name> --scope read|write`. Result: a
  0600 file at `~/.config/nier/agent-key` (or `--file`), the path printed, never the key; an
  existing file is refused without `--force`; the database holds only the hash; `list` and
  `revoke` work; a name starting `worker-` is refused (400).
- UC-agent-9 Own key per worker. Trigger: Nier starts a worker. Result: a write key named
  `worker-<worker id>` is made and given to the worker only, as `NIER_AGENT_KEY` in its env; the
  `nier` skill's client sends it before reading any key file, so a worker never needs the user's
  key file (its settings deny reading it). Writes made with it are logged under `worker-<id>` and
  undoable like any agent write. The key is revoked when the worker is marked dead (stop, swap,
  death, failed start, restart of Nier with the tmux session gone); the periodic sweep revokes any
  `worker-*` key without a live worker.
- UC-agent-8 removed (rom, 2026-12-01): no topic is private inside a user's Nier, the user
  account is the boundary, so the agent folder routes have no private-topic 403.
- UC-agent-9 (client, e2e) The Stats screen shows agent writes; Undo on one reverts it. Covered
  by the client step.
- UC-sort-4 Undo of rename, archive and kind puts the topic row back as it was (archive: and the
  scratch `tmp/` entries back from `trash/`). Each applied
  change is recorded in `sort_applied` with the state before and after.
- UC-sort-5 Undo of a merge puts events (thread and order), threads, items and the files moved
  into `from-<id>/` back. Refused when the target got new messages since.
- UC-sort-6 Undo is refused (409) while a later applied change on the same topic stands, and an
  undone change cannot be undone twice.
- UC-sort-8 Merge (and move under an area) moves the source folder's `in/ out/ work/ pending/`
  entries into the target's same dirs under `from-<source id>/`; handoffs stay. No "move it by
  hand" item is written. A name clash aborts before anything moves. Merge moves the files first,
  then writes events, threads, items, `moved_to`, the slot hand-over, the archived state and its
  `sort_applied` undo record in one transaction (`db::sort::merge_topic`); when that transaction
  fails (the undo record included) the files move back and nothing changed.
- UC-rename-thread-3 (cargo) `POST /api/agent/threads/{id}/rename {title, dry_run=true}` renames
  one thread (1 to 100 characters, no slash or newline, unique in its topic, else 400 or 409),
  recorded as `rename_thread` with Undo, which is refused once the thread was renamed again.
  `POST /api/agent/topics/{ref}/move` takes an optional `thread_name`: the moved topic's first
  thread gets that title in the same change (409 when the area already has a thread of that
  name), and Undo of the move gives it its old title back.
- UC-thread-archive-2 (cargo) `POST /api/agent/threads/{id}/archive {dry_run=true}` and
  `.../unarchive` archive one thread or bring it back, recorded as `archive_thread` or
  `unarchive_thread` with Undo; archiving stops the thread's idle worker and answers 409 while the
  thread has a running session. Topic views give each thread `archived` and `last_activity` (its
  last visible message), the topic's `last_activity` is the latest of them.
- UC-thread-engine-1 (cargo) `POST /api/agent/threads/{id}/engine {engine, model?, effort?, dry_run=false}` with a worker's own key switches a thread of that worker's topic exactly like the engine menu (swap rules, engine marker); 400 on the caller's own thread, an unknown engine, or a model or effort outside the target engine's lists (checked before anything changes); 403 for a thread of another topic, a key that is not a worker's, or a target engine that runs without command checks (no permission modes and no configured guard; only the person switches to those) unless the thread's name ends with ` (scratch)`, where any engine is allowed; 409 while that thread's agent works.
- UC-thread-create-1 (cargo) `POST /api/agent/threads {name, engine?, dry_run=false}` with a worker's own key adds a thread to that worker's own topic (an area; no topic parameter); 400 when the name does not end with ` (scratch)`, the engine is unknown or the topic is not an area; 403 for a key that is not a worker's; 409 when a thread of the topic has that name. The thread starts on the given engine or the topic's default; the agent archives it after its test.
- UC-usage-1 (cargo) `GET /api/agent/usage` and `GET /api/agent/stats` with any agent key answer with exactly the body of `GET /api/usage` and `GET /api/stats` (the person's global pool view, no topic restriction, no per-account data); read-only; 500 when the usage source is not reachable, as for the person.
- UC-thread-worker-1 (cargo) `GET /api/agent/threads/{id}/worker` with a worker's own key gives the entry of `GET /api/workers` for a thread of that worker's topic, its own thread included (state, turn, hold, bg, meta with model, effort and context gauge), or `{"state": "cold"}` when no worker runs; 403 for a thread of another topic or a key that is not a worker's; 404 for an unknown thread.
- UC-move-events-1 (cargo) `POST /api/agent/threads/{id}/events/move {from_event, to_event?,
  to_thread, dry_run=true}` moves a span of a thread's messages (to its end without `to_event`)
  after the last message of another existing thread, in the same topic or another; the dry run
  changes nothing; recorded as `move_events` with Undo, which puts them back in place.
- UC-move-events-2 (cargo) An archived target thread is unarchived in the same change, and items
  made from the moved messages follow them; Undo archives the thread again and moves the items back.
- UC-move-events-3 (cargo) The same thread, a span that is not in the thread (400), an archived
  target topic, a done target thread, a thread of the move that works or waits for an answer (409)
  are refused and change nothing.
- UC-move-events-4 (cargo) Undo is refused once the target thread has new messages or a new
  message of the source took the place of a moved one.
- UC-move-events-5 (cargo) The route defaults to a dry run, a read key gets 403, an unknown thread
  404, the write is logged in agent writes, and `POST /api/agent/undo/{id}` takes it back.
- UC-move-events-6 (cargo) A thread that is receiving a message (held before delivery) is refused
  with 409 and nothing moves.
- UC-move-events-7 (cargo) Undo refuses (409) while a worker cannot be stopped (a running
  background shell) or a thread waits for an answer, and puts the messages back once both are free.
- UC-move-events-8 (cargo) Moved messages keep their read state: the target thread's read
  position advances only over moved messages the source had read, and no message becomes unread.
- UC-move-events-9 (cargo) An item made from a moved message that already left the thread stays
  where it is and is not in the plan.
- UC-move-events-10 (cargo) A move whose undo record cannot be written changes nothing; once it can, the
  same move succeeds and is undone.
- UC-move-events-11 (cargo) A span that holds a clear or a rewind of the conversation is refused (400)
  and nothing moves.
- UC-move-events-12 (cargo) A move that would leave the Chat without a message is refused (400);
  moving only a part of it works.
- UC-move-events-13 (cargo) After a move, the next start of each thread's worker is told what left or
  came in, after its handoff and before the quoted record.
- UC-move-events-14 (cargo) After an undo, the source thread is told the messages left and then came back.
- UC-move-events-15 (cargo) Resume of a swapped session is refused (409) once messages moved into or
  out of the thread after the swap.
- UC-move-events-16 (cargo) The agent reads a thread in conversation order: moved messages come at
  their place, and the cursor `after` follows that order (400 for an id of another thread).
- UC-move-events-17 (cargo) A session still warm in the cache is not resumed over a move: both threads start
  cold and read the moved-messages section.
- UC-move-events-18 (cargo) A second identical move is refused and records nothing; the first one
  still undoes. A change of the messages or a worker started while the workers stop also answers 409.
- UC-move-events-19 (cargo) The database move refuses snapshots whose sequence number no longer matches:
  it returns nothing, no message moves, no record is written.
- UC-move-events-20 (cargo) The client page shows a discreet marker for a move; the agent reader does not.

Alternative and failure scenarios: a busy worker of either topic answers 409 (also on a dry run);
a target that is not an area for a move answers 400; an item reopen that would duplicate an open
source line answers 409; a 5xx on an agent route is reported as bug `AgentRouteFailed`.

Also covered: topic goal, notes and doc_page (`/topics/{ref}/info`, create with goal), the
`needs_you` filter, `in/` and `out/` folder listing and raw read, thread events by cursor, and
transcripts (list, scan, attach, cull, group attach by start cwd) with undo through
`sort_applied` (detach deletes the imported events and returns the session to unsorted).

Session sort (`/sort/sessions/propose`, `/sort/accept-all`) is in `session-sort.md`.
