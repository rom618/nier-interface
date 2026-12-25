---
name: nier
description: Manages the user's Nier topics, items, folders and past sessions through its agent routes. For sorting, merging, renaming, importing TODOs, undo.
compatibility: python3, a Nier agent key (NIER_AGENT_KEY in a Nier worker, else ~/.config/nier/agent-key)
---

# Nier

Nier is the app where the user talks to topics instead of Claude windows. A topic has a
conversation, items (TODOs and checks), a folder and linked past sessions. Each user has their own
Nier; `NIER_URL` names it (a Nier worker has it set to its own Nier already; outside a worker the
default is Nier's default address in `agent-apps.json`, and a user whose Nier listens elsewhere
sets `NIER_URL`). Calls go through `scripts/agent-client.py nier ...` in this skill's base
directory, by its full path, never through `python3` (only in PowerShell: `python "<full path>" nier ...`);
it only uses Nier's agent routes.

## When to use

The user asks to sort, merge, rename, move or archive topics, import TODOs, attach or cull past
sessions, or undo an earlier agent change in Nier.

## Rules

1. Read the spec first: `agent-client.py nier spec` (the same as `GET /api/agent`). Routes,
   inputs, errors and workflows are there; follow the workflow for a multi-step task. Nothing is
   copied into this skill.
2. Dry run before any change: non-GET calls are dry runs until `--apply`. Show the user the dry
   run answer, then apply.
3. Never guess an id or a topic reference. Look it up with a GET; on an ambiguous name use the
   candidates the answer lists.
4. Stop on a 409 or anything unclear, and ask the user.
5. Never answer a permission or a question of a session, and never run scripts through Nier.
   There is no route for that and there must be none; if the task seems to need one, say so.
   Closing any kind of item (`items/{id}/close`, `reopen`) only marks it closed with a note; it
   answers, approves and runs nothing, so close a script, question or permission item only when the
   user asked or its work is done elsewhere. `items/{id}/update {text, topic}` rewords or moves an
   open item. La Poste messages and imported TODO lines still open in their file are refused (403): tell the user.
6. After bulk changes, leave the user a summary item (kind later, owner person, in General) saying
   what changed. Every item names its owner: `person` only for what the user must do or check
   himself; work left for a topic's session (yours or another's) is `owner: agent`, never the
   user's Later list.
7. Every applied change, item changes included (add, close, reopen, update, owner), returns an id; to
   revert it, use the undo route with that id (the spec describes it). Keep the ids in the report.

## Keys

- In a Nier worker, `NIER_AGENT_KEY` holds a write key Nier made for that worker alone (named
  `worker-<id>`, revoked when the worker stops); the client uses it first. Never print it.
- Outside a worker: `~/.config/nier/agent-key`, created by the user with
  `nier agent-key create <name> --scope read|write`. A read key cannot write (403). Missing or
  empty: say so and ask the user; never copy one from another device.
- Never read Nier's client token, the user's key file from inside a worker, or Nier's data
  folders; the agent key and the routes are the only way in.
- A missing ability becomes a route in Nier first (a Nier item in the nier topic, owner agent); no SQL, no `docker exec`.
