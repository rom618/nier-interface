# Slash commands that really run

As rom, I want slash commands in Nier to do what they do in Claude Code, or say why not, so that
nothing opens a dialog I cannot see.

- UC-commands-1 (live) `/compact` when idle shows the "Conversation compacted" marker and the
  worker answers after it.
- UC-commands-2 (live) `/clear` empties the context (the worker no longer knows a code word given
  before) and keeps the history visible with a "Context cleared" marker.
- UC-commands-3 (live) `/memory` is refused with its reason and the worker screen shows no dialog.
- UC-commands-4 (live) Two stacked skills (`/a /b text`) pass through (only if Claude Code supports
  it).
- UC-commands-5 (e2e) The menu lists the skills of the thread from the server and never `/memory`.
- UC-commands-6 (unit) The client asks `GET /api/engines` once at start and shows only what the
  topic's engine can do: `/btw` needs `fork`, `/tasks` and the checklist `tasks`, `/compact` and the
  Compact button `compact`, `/model` `models`, `/effort` `effort`, `/context` any of models, effort or
  statusline, `/permissions` and the mode tag `permission_modes` (or `permission_hold` for the
  panel), Ctrl+B `background`, Alt+T `tasks`. A gated command typed anyway adds the line "/x is not
  available with <engine>"; the "<engine>, no permission prompts" note shows for an engine without
  `permission_hold`. An engine the list does not name has no capability; a failed list says
  "Engine features unknown".
- UC-commands-7 `/auto-items off` (`on`) turns off (on) the items Nier makes from questions and
  to-dos left in the replies of the thread's topic (UC-todo-9) and answers with a line saying the
  state; with no argument it only says it; any other argument is 400.
- Failure: `/compact` while the agent works is 409; a Nier or blocked command sent as a plain
  message is 400 with the reason; unknown names and skills pass to Claude Code.
