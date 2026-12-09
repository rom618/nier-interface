# Proposals that apply, moving a thread

As rom, I want accepting a proposal to do it, so that a split or a new thread is one click.

- UC-split-1 (live) The agent proposes a split, one click creates both topics.
- UC-split-2 (e2e) A proposal card shows what Accept will do (preview).
- UC-thread-1 (live) An accepted thread proposal adds the thread and opening it starts a worker.
- UC-move-1 (live) Move to topic moves the thread after a dry run and Undo brings it back.
- UC-move-2 (live) A moved conversation keeps its history and its worker still remembers what was said, also after Undo.
- UC-kind-1 (cargo, unit) A session proposes a kind for another topic (`propose-kind` with
  `data.topic`, id or exact name): the card stays in the proposing topic, names the target
  (`radis → area`), its preview says "sets the kind of radis to area", nothing changes before
  Accept, and Accept changes the target only. Without `data.topic` the card targets its own topic;
  an unknown topic is refused when the button is pressed.
- UC-rename-thread-1 (e2e) More > Rename thread opens a small sheet with the thread's title; Enter
  or Rename renames it (`POST /api/threads/{id}/rename {title, dry_run: false}`), the topic keeps its
  name, and the toast's Undo opens Sort on the Applied tab.
- UC-rename-thread-2 (e2e, cargo) A title another thread of the topic already has, an empty one or
  one with a slash is refused; the sheet stays open with the error.
- UC-thread-archive-1 (e2e, cargo) More > Archive thread (`POST /api/threads/{id}/archive {dry_run:
  false}`) hides the thread from the thread list and opens the most recent other thread; the list ends
  with "Archived threads (N)", which shows them; More > Unarchive thread brings one back. A thread
  with a running session is refused with a toast. The toast's Undo opens Sort on the Applied tab.
- UC-thread-order-1 (e2e) The thread list puts the most recently active thread first (last visible
  message, a thread without one by its creation), moves a thread to the top when a message arrives in
  it, and scrolls when long; it, the left column and the rail scroll without a visible bar.
- UC-split-4 (cargo) Split topic... with whole threads: a dry run shows what moves and changes
  nothing; Split moves the threads with their items into the new task topic, recorded as `split` with
  Undo, which brings them back and archives the new topic.
- UC-split-5 (cargo) Splitting out the only thread is allowed: the source is archived, points to
  the new topic and hands it its slot; Undo makes it active again with its slot.
- UC-split-6 (cargo) Split from here... on a message: that message and every later one become the
  first thread of the new topic (numbered from 1); the source thread keeps the earlier ones; Undo
  puts them back in place.
- UC-split-7 (cargo) Undo is refused once the split-off thread has new messages or a new message of
  the source took the place of a moved one; a hidden event that did (the retired worker's handoff
  turn) moves after the messages put back and does not block it.
- UC-split-8 (cargo) A bad split (no part, a thread of another topic, a thread in two parts, the
  same name twice, a taken name, a thread moved and cut, a range that is not in the thread) is
  refused and changes nothing.
- UC-split-9 (cargo) An agent's `propose-split` with `threads` moves them on Accept, the preview says
  so.
- UC-split-3 (unit) A `propose-topic` card whose name or goal is close to an active topic says
  "Similar: <topic>, use it instead?"; "Use <topic> instead" refuses it with the note "A similar
  topic exists: <topic>. Use it instead of making a new topic." for the agent.
- Failure: a proposal that cannot apply stays open and shows the error; moving the only thread of a
  topic is refused (merge instead, or split, which allows it); moving a working thread or one with an open prompt is 409.
