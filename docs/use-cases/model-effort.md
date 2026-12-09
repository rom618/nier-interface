# Model, effort and context

As rom, I want to see and change the model, effort and context use of a worker without leaving
Nier, so that I never type /model into a hidden dialog.

- UC-model-1 (live) Effort high on an idle Haiku topic restarts it on the same session, the status
  says high and it still remembers a word given before.
- UC-model-2 (live) A model switch during a turn applies after it and the next reply's usage names
  the new model.
- UC-model-3 (e2e) The chip shows model, effort and context; choosing high calls the route.
- UC-context-1 (live) The chip shows the same percentage as the status line after the first reply.
- UC-context-2 (unit) When a managed policy's status line replaces Nier's, each reply's usage still
  streams an estimate (model and context from the transcript, effort from the topic) to the chip,
  with the cache warm for an hour after that reply (and after each warm-up) like a status would say.
- UC-context-3 (unit, live) The estimate divides by the window Claude Code gives the model: 1M for
  Opus 5.5, Sonnet 5.5 and Haiku 5.5 with no `[1m]`, so the chip shows the same percentage as
  Claude Code's `/context`.
- Scenario: the percentage turns amber at 80%; the menu has Compact and Clear; "applies after this
  turn" shows when busy. Bypass only in /permissions and this menu (decision D6).
- UC-model-4 (unit) A pi topic (no `models`, `effort` or `statusline` in `GET /api/engines`) shows no
  chip; the menu shows only the parts the engine has (cache line with `warming`).
- Failure: an effort outside low, medium, high, xhigh, max or a malformed model is 400; a model or
  effort on a pi topic is 409 (pi has neither capability, `GET /api/engines`).
