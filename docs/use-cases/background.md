# Background a running command (Ctrl+B)

As rom, I want Ctrl+B to send a long foreground command to the background, as in Claude Code, so
that the agent goes on while it runs.

- UC-bg-1 (live) Ctrl+B with a foreground `sleep` running sends it to the background: the
  transcript tool result carries Claude Code's background text within 10 s, the tool shows as in
  background and the agent goes on.
- UC-bg-2 (e2e) Ctrl+B with nothing running says so ("no command is running in the foreground").
- UC-bg-3 (live) `/tasks` lists the running background sleep.
- Failure: no worker is running (409); a pi worker has no background commands (409 with that
  reason); the server message shows in a toast, never swallowed.
