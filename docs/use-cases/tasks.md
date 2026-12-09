# Task list of a thread (Alt+T)

As rom, I want each session to keep the requests I gave it as tasks, with where each stands, so
that I know where a request I made a while ago is at ("i told you to fix image pasting a while
ago, and i have no idea where that task is at", rom 2026-12-08).

- UC-tasks-1 (e2e, live) The worker's task tool calls (TaskCreate, TaskUpdate, TodoWrite) become the
  thread's task list in the left column, above Background (open tasks first, finished ones under
  "Done (n)"), never inside the conversation ("je ne veux pas voir cette list ici", then "met la a
  gauche", "ouverte par défaut, et a mettre au dessus des sous-agents", rom 2026-12-08). It is open
  by default; its header, Alt+T or the header chip "tasks N" (N open tasks) fold or show it, and the
  choice is kept (`prefs.tasksOpen`). The chip and Alt+T open the left column when it is folded.
- UC-tasks-2 (backend, e2e phone) `GET /api/threads/{id}/tasks` lists the tasks of the thread's
  current engine session: a worker restarted with a resume of the same session keeps them, a new
  session (swap, cold start) starts empty; an unknown thread is 404; no tasks gives an empty list. On
  the phone the chip opens the full-screen column with the list.
- UC-tasks-3 (unit, e2e) Each task shows its progress as 5 diagonal bars (filled in the accent
  colour), from `metadata.progress` of TaskCreate or TaskUpdate: 0 to 5 steps, a percentage (number
  6 to 100 or "60%") or a fraction ("3/4") mapped to 5; a null key clears it; a completed task fills
  all 5. The tooltip gives the exact value and the task's description: "3/5 — branch x, waiting for
  review".
- UC-tasks-4 (cargo) The bootstrap of an engine with a task list (not Chat) tells the worker: every
  request of the user becomes a task at once with the user's words, in_progress when started,
  completed only when done and verified, its description says where it stands and
  `metadata.progress` follows it, never dropped silently. The handoff asks for the requests still
  open with where they stand and their progress, and a restart's bootstrap asks the worker to
  recreate them with TaskCreate before replying.
- Engines without a task tool: pi has none (its tools are read, bash, edit, write), so its threads
  show no list and its workers are not told about one; Codex is not a worker engine of Nier (only
  its transcripts are read).
- Failure: if workers get no task tools, Alt+T and the chip do nothing (decision D10) rather than
  show an empty panel.
