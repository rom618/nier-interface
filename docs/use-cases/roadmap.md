# Road map and task order

The agent says what each task comes after and when it may start; Nier keeps the order, refuses what
does not hold, and draws the road map of each topic. A task is an item (later, owner agent), so it can
come after another task, a question of the user or a script.

## Stories

- As the user, I want proper causality between the tasks given to agents, and a date on those that
  wait for one, so that I see what leads to what.
- As the user, I want a road map made by itself and clickable, so that I find the conversation behind
  each step.
- As an agent, I want to state only what Nier cannot know (text, order, date, state), so that the list
  stays right.

## Use cases

Actor: a worker through `task_add`, `task_set` and `task_list` unless noted.

- UC-roadmap-1 order. Trigger: `task_add {text, after: [ids]}`. Main: the task is added after those
  items; the answer says `#12 added` and whether it is locked or waits for the user; `task_list` shows
  the order; `task_set {state: done}` answers which tasks can start now. Alternatives: `after` may name
  an item of another topic that is not private; `task_set {after}` replaces the open predecessors and
  keeps the finished ones.
- UC-roadmap-2 date. Trigger: `from` on `task_add` or `task_set` (a date means 09:00 local). Main: the
  task is locked until then, is listed with the date and wakes its topic when due; `from: null` clears
  it. Alternatives: a date that does not exist or lies more than 2 years ahead is refused.
- UC-roadmap-3 legacy links. Actor: a session started earlier, or the agent API. Trigger: `todo-for-me`,
  `todo-wait`, `item-done`, `task-add`, `task-update`, `after_item`, TaskCreate, TaskUpdate (with
  `addBlockedBy`, `addBlocks`), TodoWrite, `update_steps`. Main: they write the same items and links.
  Alternatives: a missing order never fails them, and they may finish a task whose predecessor is open;
  loops and unknown ids are refused everywhere.
- UC-roadmap-4 map. Actor: user. Trigger: the Road map button or `/roadmap`. Main: per topic a chapter
  with its tasks in order (`GET /api/roadmap?topic=`), each done, running, waiting for the user, ready,
  locked or skipped, a gate before a task with a future date, and the count of done tasks. Alternatives:
  open tasks with no link and no date are folded under "No order given"; finished tasks show when linked
  to something shown or finished in the last 7 days; without a topic, every active topic that is not
  private and has something to show.
- UC-roadmap-5 click. Actor: user. Trigger: a node. Main: its state, what it comes after, what it
  unlocks, and Open conversation at the message that made it, else at its conversation.
- UC-roadmap-6 refusals. Trigger: an unknown id, a loop, starting or finishing a task whose predecessor
  is open, dropping a task others come after. Main: the call is refused with what to do instead, and
  nothing is written.
- UC-roadmap-7 required order. Trigger: `task_add` without `after`. Main: refused; `[]` says that
  nothing blocks the task.
- UC-roadmap-8 short task list. Actor: user. Trigger: opening the left column. Main: one short row (text
  cut at two lines) per task this conversation can move now (running, ready or due); a click unfolds its text, note, age and
  actions. Everything else open in the topic (parked, locked, waiting for a date, asked in another
  conversation) is one line, "N more on the road map", which opens the map; an open task can be
  dismissed there too. Nothing that was under "Kept by the agent" is lost (rom, 2026-12-26: "tasks feel
  cluttered now").
- UC-roadmap-9 phone. Actor: user on the phone. Main: the map and the detail of a node read the same,
  top to bottom; on a read-only device nothing on it writes.
- UC-roadmap-10 decision forks. Trigger: a question with two or more choices that are not yes or no is
  answered. Main: the map shows the way taken and, in one node, the ways left; what comes after the
  question hangs on the way taken. Alternatives: a question asked while a task ran hangs on that task; an
  open question or script that something comes after reads as waiting for the user.
- UC-roadmap-11 other topic. Trigger: a task comes after an item of another topic. Main: that item shows
  in the chapter with its topic and is not counted.
- UC-roadmap-12 migration. Trigger: the first start with migration 0048. Main: every task of the old
  thread lists that was not removed becomes an item with its state and times, every `after_item`
  becomes a link. Alternatives: finished tasks made this way stay out of the Closed list, as do all
  tasks made by the task tools unless the person closed them.
