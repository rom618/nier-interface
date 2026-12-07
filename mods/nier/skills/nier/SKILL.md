---
name: nier
description: Manages rom's Nier topics, items, folders and past sessions through its agent routes. For sorting, merging, renaming, importing TODOs, undo.
compatibility: python3, a Nier agent key in ~/.config/nier/agent-key
---

# Nier

Nier is the app where rom talks to topics instead of Claude windows. A topic has a conversation,
items (TODOs and checks), a folder and linked past sessions. Each user has their own Nier: rom's
on 127.0.0.1:7340 (the default in `agent-apps.json`), work's on 127.0.0.1:7341 (run with
`NIER_URL=http://127.0.0.1:7341`; a Nier worker has `NIER_URL` set to its own Nier already). Calls
go through `scripts/agent-client.py nier ...` in this skill's base directory, by its full path,
never through `python3`; it only uses Nier's agent routes.

## When to use

rom asks to sort, merge, rename, move or archive topics, import TODOs, attach or cull past
sessions, or undo an earlier agent change in Nier.

## Rules

1. Read the spec first: `agent-client.py nier spec` (the same as `GET /api/agent`). Routes,
   inputs, errors and workflows are there; follow the workflow for a multi-step task. Nothing is
   copied into this skill.
2. Dry run before any change: non-GET calls are dry runs until `--apply`. Show rom the dry run
   answer, then apply.
3. Never guess an id or a topic reference. Look it up with a GET; on an ambiguous name use the
   candidates the answer lists.
4. Stop on a 409 or anything unclear, and ask rom.
5. Never answer a permission or a question of a session, and never run scripts through Nier.
   There is no route for that and there must be none; if the task seems to need one, say so.
6. After bulk changes, leave rom a summary item (kind later, in General) saying what changed.
7. Every applied change returns an id; to revert it, use the undo route with that id (the spec
   describes it). Keep the ids in the report.

## Keys

- `~/.config/nier/agent-key`, created by rom with `nier agent-key create <name> --scope read|write`.
  A read key cannot write (403). Missing or empty: say so and ask rom; never copy one from
  another device.
- Never read Nier's client token or its data folders; the agent key and the routes are the only
  way in.
- A missing ability becomes a route in Nier first (a Nier item in the nier topic); no SQL, no `docker exec`.
