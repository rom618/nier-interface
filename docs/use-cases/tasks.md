# Agent task list (Ctrl+T)

As rom, I want to see the agent's checklist under its spinner, as in Claude Code, so that I know
which step it is on.

- UC-tasks-1 (e2e, live) The worker's task tool calls (TaskCreate, TaskUpdate, TodoWrite) become a
  checklist (done tick, in progress spinner, todo circle), at most 5 rows plus "N more". It updates
  as the agent works. Ctrl+T hides and shows it (no modal).
- UC-tasks-2 (backend) `GET /api/threads/{id}/tasks` lists only the current worker's tasks; an
  unknown thread is 404; no tasks gives an empty list.
- Main scenario: ask Haiku to make a 3 step task list, mark step 1 in progress, then complete it;
  the list shows the states in turn.
- Failure: if workers get no task tools, Ctrl+T is removed (decision D10) rather than left broken.
