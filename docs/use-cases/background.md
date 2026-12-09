# Background a running command (Ctrl+B)

As rom, I want Ctrl+B to send a long foreground command to the background, as in Claude Code, so
that the agent goes on while it runs.

- UC-bg-1 (live) Ctrl+B with a foreground `sleep` running sends it to the background: the
  transcript tool result carries Claude Code's background text within 10 s, the tool shows as in
  background and the agent goes on.
- UC-bg-2 (e2e) Ctrl+B with nothing running says so ("no command is running in the foreground").
- UC-bg-3 (live) `/tasks` lists the running background sleep.
- UC-bg-5 (e2e) The left column is always shown on the desktop ("the menu on the left has no reason
  to open and close anymore. we should be able to click on \"background\" or \"files\" to show them in
  the same background", rom 2026-12-09). The header chips "background" and "files" (and Alt+T for
  Tasks & background) switch what it shows, in the same place; Tasks & background is the default and
  each thread keeps the view last chosen, also after a reload. On the phone the chips open it full
  screen and Collapse goes back.
- Failure: no worker is running (409); a pi worker has no background commands (409 with that
  reason); the server message shows in a toast, never swallowed.
