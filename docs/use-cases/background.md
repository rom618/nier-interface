# Background a running command (Ctrl+B)

As rom, I want Ctrl+B to send a long foreground command to the background, as in Claude Code, so
that the agent goes on while it runs.

- UC-bg-1 (live) Ctrl+B with a foreground `sleep` running sends it to the background: the
  transcript tool result carries Claude Code's background text within 10 s, the tool shows as in
  background and the agent goes on.
- UC-bg-2 (e2e) Ctrl+B with nothing running says so ("no command is running in the foreground").
- UC-bg-3 (live) `/tasks` lists the running background sleep.
- UC-bg-4 (unit, e2e) The number next to a sub-agent (agents column row and open view) is its
  context size at its last request (input + cache write + cache read of the latest assistant
  message), as Claude Code shows it, e.g. `Haiku, 12s, 152.0k`. Hovering it lists: Context at last
  request, Output total, Cache read total, Cache write total, New input total (sums over every
  request). Fed by `tokens`, `output_tokens`, `cache_read_tokens`, `cache_write_tokens` and
  `input_tokens` of `GET /api/threads/{id}/subagents` (0 for background shells, which show none).
- UC-bg-5 (e2e) The left column is always shown on the desktop ("the menu on the left has no reason
  to open and close anymore. we should be able to click on \"background\" or \"files\" to show them in
  the same background", rom 2026-12-09). The header chips "background" and "files" (and Alt+T for
  Tasks & background) switch what it shows, in the same place; Tasks & background is the default and
  each thread keeps the view last chosen, also after a reload. On the phone the chips open it full
  screen and Collapse goes back.
- UC-bg-6 (unit) A sub-agent that ends its turn to wait for a command it left in the background is
  still listed as running, not under Finished, until it reports. Claude Code sends status
  `completed` for it with the summary "is waiting on its own background work"; that notice ends
  nothing. A session with such an agent is not swapped while idle, like with any running agent.
- Failure: no worker is running (409); a pi worker has no background commands (409 with that
  reason); the server message shows in a toast, never swallowed.
