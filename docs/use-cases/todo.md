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
- As rom, I want Later to hold only what I must do, so that a session's own next step ("La Poste
  U1: to test…") does not sit in my list ("si c'est a toi, pourquoi il est dans ma litse de tache a
  faire?", rom 2026-12-09).
- As rom, I want to find what became of an item once I sent or closed it, so that it does not vanish
  without a trace ("et ou sont-ils parti une fois envoyé?", rom 2026-12-09).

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
  answers 400; an imported TODO line still open in its file ("imported from <file>", the exact
  `source_text` line is still in that absolute file) or a La Poste message answers 403 with
  a message telling the worker to tick the line or tell the user it looks done (the person makes items only by
  importing TODO lines, so those stay theirs); an imported line ticked or removed from its file, or
  whose file is gone, closes like any other (`POST /api/agent/items/{id}/close` likewise); an item that is not open 409. `topic_items` (MCP, `GET /internal/items`) lists the open later/check
  items of the worker's topic.
- UC-todo-6b same item twice. Trigger: a worker presses an item verb (`todo-for-you`, `check-this`,
  `approve`, a proposal...) while an open item of the same topic, kind and owner has the same text once
  trimmed, spaces collapsed and lowercased (for proposals the verb must match too). Main: nothing is
  created and no button line is added; the answer is `{"shown": true, "item_id": <existing>,
  "existing": true}`. The agent API `POST /api/agent/items` folds text the same way (`changed: false`).
  Alternatives: a closed or dismissed item does not count; items do not store the verb, so
  `check-this` and `review` (both `check`) or `approve` and `blocked` (both `decision`) with the same
  text count as one. A route card is the same only with the same target and the same message (folded
  the same way).
- UC-todo-7 the worker's bootstrap `## Topic` block lists the first 10 open later/check items with the
  total (open tasks are listed in their own block, roadmap.md) and carries the layout paragraph (also
  UC-files-11).
- UC-todo-9 items from a reply. Trigger: a worker turn ends (Claude Code Stop) with a reply that
  asks the person something ("Tu veux que je … ?") while the turn pressed no item button (signal with an item verb, AskUserQuestion,
  ExitPlanMode). Main: Nier gives the final text of the reply and the thread's open items to Haiku
  (a throwaway Claude Code worker, no tools, 20 s at most; each open item listed with its id and
  full text) with the topic's name and makes at most 6
  items, questions only: a question (blocking, with an answer type: yes/no with two buttons, options with 2 to 6
  buttons, or open with none; "other" stays under the buttons; a question whose type does not
  fit its choices (or has none) is kept as an open question with no buttons, and logged). A to-do or a check the classifier returns is dropped: what a reply tells the
  person to do stays in the reply (rom, 2026-12-23: of 62 to-dos made in 30 days the person closed 1). A reply that lists numbered questions
  with its recommendations ("answer ok if they suit you", as when a form could not show) makes one
  question per numbered question, up to 6, each with the recommended answer first and marked, then
  the other answer(s). Each item has `origin: "auto"`, the whole question or instruction as text, in the
  reply's language and never cut (the short line is only for display), the quoted sentence as `body` and the reply's `event_id`. Answering it is a
  normal item answer: the question's answer goes to the session at once, the others with the next
  message. Alternatives: Haiku finds nothing (small talk, a report) and nothing is made; an item
  whose quote is not in the reply is dropped; an open item of the thread with the same text or made
  from the same sentence, or one Haiku judges the same intent, is not made again; an item made for the person during the turn some other way
  (agent API from Bash or a sub-agent) stops the classification; a sentence that sends the person to an item or question of
  another topic, or advises about it, makes nothing here; neither do announcements of what the assistant
  will show or ask later, work in progress or already done or authorised, the assistant's or a
  sub-agent's own next steps and waits, its internal plans, reviews and findings, and a line that
  restates an open item, a request to verify, look at or test something (never turned into a question)
  and a statement reworded as a question (when in doubt, no item); a question is kept only when its
  quoted sentence has a "?" or a request marker ("dis-moi", "tu veux", "ton accord", "let me know"
  ...), or sits in a list under a paragraph that asks for answers; a sentence
  asking the person to report later ("dis-moi quand", "let me know when") makes nothing; the person wrote
  again before Haiku answered and nothing is made; internal turns, interrupted turns, the Chat topic
  and sort runs are never classified. `/auto-items off` (or `on`) in a thread turns it off (on) for
  its topic; it is on by default. The worker rules say that work with a step only the
  person can do stays with the agent, which asks for that step in the chat; `todo-for-you` is for a
  step the person asked to be reminded of or put off.
- UC-todo-8 (client step, e2e) the topic list shows open counts, the blocking mark, the "needs you"
  filter and "not started".
- UC-todo-9 an agent's own to-do. Trigger: a worker presses `todo-for-me` (its next step must outlive
  the session). Main: a later item with owner `agent`, which is a task (tasks.md, roadmap.md); every
  other item is owner `person`. It is not an open item of the topic for the person (`open_items`,
  `needs_you`, even when old), is left out of the Later menu, the margin list, the rail, the "other
  topics" count, the topic switcher counts and the new-item toast, and shows in the left column's
  Tasks section and on the road map. `item-done` or `task_set` closes it. The same text pressed with
  `todo-for-you` is another item (owner person). The bootstrap ITEMS_RULE and the `signal` description
  say `todo-for-you` is only for a step the user asked to be reminded of or put off, never for the
  agent's own next steps (to test, to finish, to propose).
- UC-todo-13 an agent's to-do that waits. Trigger: a worker presses `todo-for-me` with `data.not_before`
  (a date, `YYYY-MM-DD` meaning 09:00 local, or a time) and or `data.after_item` (an item id), or
  `todo-wait` on a to-do of its topic (`data.id`; a null key clears that part), or an agent uses the
  same fields on `POST /api/agent/items` and `/items/{id}/update`, or `after` and `from` of the task
  tools. Main: the wait is stored on the item; every part must be met; items chain (C after B after A).
  `after_item` replaces the open predecessors and keeps the finished ones; null clears them all.
  Failures (400, nothing written): an item of the person, the item itself, an unknown item (or one of
  another private topic), one already over, a cycle, a date that does not exist or more than 2 years
  ahead. Result: the answer says what it waits for.
- UC-todo-14 due to-dos are marked. Trigger: the date passed and every predecessor is over (closed,
  dismissed, gone, or a script that ran). Main: the to-do reads `due` in `topic_items` and in the
  lists of the bootstrap, where it comes first; a waiting one reads `after #12` or `from <date>`; the
  Tasks column shows a due one, the road map shows both.
- UC-todo-15 a due to-do starts its agent. Trigger: every minute Nier looks for due to-dos it has not
  woken yet that have a date or a predecessor which is gone or ended in another conversation (a chain
  inside one conversation wakes nobody). Main: one message per topic with all of them (why each is due,
  that the user did not write it and it grants no permission) goes to the thread of the oldest one, or
  the topic's last active open thread; each item is woken once, and a changed wait can wake it again.
  At most 3 messages in 24 h over all topics. Held back (the items stay due): the topic is not active,
  the thread is paused, a turn runs, a dialog, question or permission is open, a held message waits,
  the thread was active in the last 10 minutes, the machine is offline, every account is full or the
  limits refuse. A message that cannot be sent is released and tried again after an hour.
- UC-todo-10 agent API owner. Main: `POST /api/agent/items` requires `owner`, `person` (rom must do or
  check it) or `agent` (work handed to a topic's sessions, the bootstrap's "tell the <name> topic"
  way); a missing or other value is 400. The answer's item carries `owner`. An add (when it
  changes something) and every agent close, reopen or update answer a change `id`; `POST
  /api/agent/undo/{id}` withdraws the added item or puts the closed, reopened or edited one back,
  409 when a later change on the item stands or the item changed since.
- UC-todo-11 Closed. Trigger: rom clicks Closed at the bottom of the Later menu (or the margin list)
  for the open topic, or at the bottom of the "other topics" rail for every topic; the later chip
  stays in the header when nothing is open so the topic's Closed stays one click away. Main:
  `GET /api/items/closed?topic=<id>` (all topics without it) lists the items closed or dismissed in
  the last 30 days, newest first: the item's short text, its result line (`applied: set the kind of
  radis to area`, `sent to fun`, `replied`, `done by the agent: …`, `dismissed`), who closed it (you,
  the agent, Nier, from `closed_by`) and how long ago (time in the tooltip), plus the topic in the
  global list; a search box keeps the rows whose text, line, closer or topic hold every word. Back
  returns to the list. Alternatives: nothing closed shows "Nothing closed in the last 30 days";
  older items are left out.
- UC-todo-12 migration 0033. Main: open later items the agent API made (no thread, no source file, not
  La Poste, no pending) become owner `agent` in one pass; every closed or dismissed item gets
  `closed_by` from its line (`done by the agent: …` and `closed by the agent: …` agent; `expired`,
  `sorted elsewhere`, `sent to the agent` and `La Poste changed: …` Nier; the rest the person). The
  database is copied before pending migrations.
