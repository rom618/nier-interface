# Task list of a thread (Alt+T)

As rom, I want each session to keep the requests I gave it as tasks, with where each stands, so
that I know where a request I made a while ago is at ("i told you to fix image pasting a while
ago, and i have no idea where that task is at", rom 2026-12-08).

A task is an item of the topic (roadmap.md); the list of a thread is the tasks that thread made or
took up.

- UC-tasks-1 (e2e, live) The worker's tasks (`task_add`, `task_set`; TaskCreate, TaskUpdate and
  TodoWrite of sessions started earlier) show in the left column, above Background (open tasks first,
  finished ones under "Done (n)"), never inside the conversation ("je ne veux pas voir cette list ici",
  then "met la a gauche", "ouverte par défaut, et a mettre au dessus des sous-agents", rom
  2026-12-08). The left column is always shown (UC-bg-5), so the list is too; Alt+T or the header chip
  "tasks N" (N tasks that can move now, UC-roadmap-8) switch the column to Tasks & background when it shows Files.
- UC-tasks-2 (backend, e2e phone) `GET /api/threads/{id}/tasks` lists the tasks of the thread kept by
  Nier (they survive a new session, see UC-tasks-6); an unknown thread is 404; no tasks gives an empty
  list. On the phone the chip opens the full-screen column with the list.
- UC-tasks-3 (unit, e2e) Each task shows its progress as 5 diagonal bars (filled in the accent
  colour), from `progress` of `task_set` (or `metadata.progress` of TaskCreate or TaskUpdate): 0 to 5
  steps, a percentage (number 6 to 100 or "60%") or a fraction ("3/4") mapped to 5; a null key clears
  it; a finished task fills all 5. The tooltip gives the exact value and the task's note.
- UC-tasks-4 (cargo) The bootstrap of an engine with tools (not Chat) tells the worker: every request
  of the user becomes a task at once with the user's words and what it comes after, set to run when
  started, done only when done and verified, its note says where it stands. The open tasks are listed
  with their ids; nothing is recreated after a restart.
- UC-tasks-6 (cargo) The list is kept by Nier and survives a restart of Nier, a new session (sweeper
  swap, rewind restart) and an engine switch: the same tasks keep the same ids.
- UC-tasks-7 (cargo) A task deleted or dropped is kept as a dismissed item and hidden from the list.
- UC-tasks-8 (cargo) An engine with a plan tool of its own (agy, `update_steps`) has the plan mirrored
  into the same tasks; the `signal` verbs task-add and task-update still work (task-add answers the
  item id; an unknown number is 400).
- Failure: if workers get no task tools, Alt+T and the chip do nothing (decision D10) rather than
  show an empty panel.
