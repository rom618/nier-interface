# TODO in Nier

Nier owns the TODO list. The `## Open` and `## Checks` lines of the docs pages and the hand part
of `TODO.md` are imported once into items (kind `later` for Open, `check` for Checks); from then
on the items live in the Nier DB and nothing is written back to any docs repo. Each user runs
their own Nier instance, so the import is owner-aware (`todo_owner`, env `NIER_TODO_OWNER`,
default `$USER`, empty when both are unset).

## Stories

- As rom, I want my docs TODO lines to become Nier items under the right topic, so that one list
  shows what I must do and where.
- As rom, I want closing an item in Nier to leave my docs untouched, so that no tool edits and
  commits my pages behind my back.
- As rom, I want the import to be a dry run first and repeatable, so that I can fix the mapping
  and run it again without duplicates.
- As the work user, I want my own Nier to import only work pages and `work:` lines, so that the two
  lists never mix.
- As an agent, I want to see my topic's open items and mark one done, so that finished work does
  not stay on the list.

## Use cases

Actor: rom (or the work user) through the client or the agent route, unless noted. The import is
`POST /api/todo/import {dry_run=true, map={}}`; the answer lists every line with its `file`
(`<repo dir>/<path>`), `line`, `text`, `kind`, `target {topic_id | new_topic | general}`, `action`
(`add`, `adopt`, `present`, `skip`) and `skipped` (`other_owner`, `map`, `duplicate`), plus the counts
`created_topics`, `added`, `adopted`, `skipped_other_owner`. Map keys are `<file>:<line>`, values
`<topic id>`, `<topic name>`, `new:<name>`, `general` or `skip`; a bad key or target is 400.

- UC-todo-1 pages map to topics. Main: a page whose `folder:` front matter matches a folder of a
  topic (through `topic_folders`, legacy paths included) goes to that topic; otherwise a page whose
  `name:` equals a topic name; a machine page `<host>` goes to a topic named `<host>`.
- UC-todo-2 a page without a topic. Main: a new topic named after the page (kind `area`; status
  active becomes active, dormant becomes paused, done becomes done; `doc_page` set to
  `<repo dir>/<path>`); several lines of one page share it.
- UC-todo-3 hand-written `TODO.md` lines (above the BEGIN marker). Main: a `## Section` named like a
  topic goes to it, any other section makes a new paused topic named after it, lines under no
  section go to General (the `_unfiled` topic is renamed General and made kind `general`, or
  General is created). Alternatives: a map value moves a line; `skip` drops it; for owner `rom` a
  line starting `work:` is skipped and listed; for owner `work` only those lines are taken, with the
  prefix stripped.
- UC-todo-3b owner `work`. Main: only `owner: work` pages and `work:` hand lines are imported;
  everything else is listed as skipped. For any other owner, pages with `owner: work` are skipped
  and listed; `owner: rom`, `owner: shared` and ownerless pages are taken.
- UC-todo-4 import twice. Main: the second run adds nothing and creates no topic. Mirrored items
  from the old sync (same file and line text, no topic) are adopted: their topic is filled. An item
  closed or dismissed since stays closed while its line is still in the page.
- UC-todo-5 closing an imported item. Main: answer `done`, then send; the item closes with the line
  `<short>: done`; no docs file changes and nothing is committed.
- UC-todo-6 `item-done`. Trigger: the worker presses `signal` verb `item-done` with `data.id` and a
  text. Main: an open `later` or `check` item of the worker's topic that an agent created (a button of
  any thread of the topic, a session from before a restart, or the agent API) closes with the line
  `done by the agent: <text>`. Alternatives: an item of another topic, a missing id, or another kind
  answers 400; an imported TODO line ("imported from <file>") or a La Poste message answers 403 with
  a message telling the worker to tell the user it looks done (the person makes items only by
  importing TODO lines, so those stay theirs); an item that is not open 409. `topic_items` (MCP, `GET /internal/items`) lists the open later/check
  items of the worker's topic.
- UC-todo-6b same item twice. Trigger: a worker presses an item verb (`todo-for-you`, `check-this`,
  `approve`, a proposal...) while an open item of the same topic and kind has the same text once
  trimmed, spaces collapsed and lowercased (for proposals the verb must match too). Main: nothing is
  created and no button line is added; the answer is `{"shown": true, "item_id": <existing>,
  "existing": true}`. The agent API `POST /api/agent/items` folds text the same way (`changed: false`).
  Alternatives: a closed or dismissed item does not count; items do not store the verb, so
  `check-this` and `review` (both `check`) or `approve` and `blocked` (both `decision`) with the same
  text count as one. A route card is the same only with the same target and the same message (folded
  the same way).
- UC-todo-7 the worker's bootstrap `## Topic` block lists the first 10 open later/check items with the
  total and carries the layout paragraph (also UC-files-11).
- UC-todo-9 items from a reply. Trigger: a worker turn ends (Claude Code Stop) with a reply that
  asks the person something or leaves them an action or a check ("Tu veux que je … ?", "Il te reste
  à …") while the turn pressed no item button (signal with an item verb, AskUserQuestion,
  ExitPlanMode). Main: Nier gives the final text of the reply and the thread's open items to Haiku
  (a throwaway Claude Code worker, no tools, 20 s at most) and makes at most 3 items: a question
  (blocking, with the options the reply lists when there are 2 to 6, else a free answer), a `later`
  (todo-for-you) or a `check` (check-this). Each item has `origin: "auto"`, a one-line text in the
  reply's language, the quoted sentence as `body` and the reply's `event_id`. Answering it is a
  normal item answer: the question's answer goes to the session at once, the others with the next
  message. Alternatives: Haiku finds nothing (small talk, a report) and nothing is made; an item
  whose quote is not in the reply is dropped; an open item of the thread with the same text or made
  from the same sentence, or one Haiku judges the same intent, is not made again; the person wrote
  again before Haiku answered and nothing is made; internal turns, interrupted turns, the Chat topic
  and sort runs are never classified. `/auto-items off` (or `on`) in a thread turns it off (on) for
  its topic; it is on by default. The worker rules also say that anything the person must answer,
  do or check becomes an item, never only a sentence of the reply.
- UC-todo-8 (client step, e2e) the topic list shows open counts, the blocking mark, the "needs you"
  filter and "not started".
