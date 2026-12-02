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
- Failure: `/compact` while the agent works is 409; a Nier or blocked command sent as a plain
  message is 400 with the reason; unknown names and skills pass to Claude Code.
