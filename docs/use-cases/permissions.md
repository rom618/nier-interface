# Permission prompts and questions

As rom, I want permission prompts and questions to give me what Claude Code does, so that I decide
with full information.

- UC-ask-1 (live) AskUserQuestion shows as a real form with tabs and options and the chosen answers
  reach Claude Code; UC-ask-1b the same at phone width.
- UC-ask-2 (live) "Chat about this" denies the form with the message and the agent answers in the
  chat.
- UC-ask-3 (live) A form answered with the mouse only.
- UC-ask-4 (e2e) A draft typed before a form opens is still in the box once the form is answered:
  the box hides while the form shows and lets go of the focus, so the form's keys (digits, Enter,
  Ctrl+Enter) answer the form instead of typing into or sending the draft (WebKitGTK, the desktop
  app's engine, keeps the focus in a hidden box).
- UC-perm-1 (live) An Edit permission shows the diff; Allow always means the next edit asks nothing.
- UC-perm-2 (live) Deny with a comment: the transcript tool result carries the comment.
- UC-perm-3 (e2e) An edit permission shows a colored diff.
- Scenario: the Allow always label names the rule (domain, command prefix); /permissions lists the
  rules with Remove and the mode.
- Failure: removing a rule restarts an idle worker so it applies; a comment on Allow reaches the
  running turn.
- UC-judge-3 (unit) A pi conversation (the engine is chosen per conversation) always runs in Auto
  whatever the topic's mode, with one notice "pi runs in Auto: nothing checks its commands, neither
  Nier nor the permission judge."; the topic's mode is never changed by an engine, and
  `POST /api/threads/{id}/mode` answers `effective: "auto"` for it.
- UC-judge-4 (unit) `POST /api/threads/{id}/engine` on a conversation with a live idle worker
  restarts it at once from a summary (`applies: "now"`), writes a marker "Engine changed: A -> B,
  resumed from a summary" and the next message starts the new engine; with no worker it answers
  `next_start` and still writes the marker. It answers 409 "the agent is working; change the engine
  when it is idle" while the agent works or waits for an answer, and 409 "the agent did not write its
  summary; the engine is not changed" when the summary fails; the engine stays unchanged.
- UC-judge-1 (unit) With `NIER_PERMISSION_JUDGE=external` a worker's `PermissionRequest` hook matches
  only `AskUserQuestion`: the external judge (the company garde-fou) answers every tool permission,
  Nier still shows question forms. Default `nier` keeps the hook on every tool.
- UC-judge-2 (unit) With `external`, a new Claude Code topic starts in Default; a topic still in Auto
  keeps its stored mode but its worker starts in Default and the thread shows one notice saying so.
- Failure: `external` with `KEEPERS_GARDE_FOU_QUESTIONS=fenetre` stops `nier` at start (the judge's
  dialog would open in a tmux pane nobody sees); an unknown judge stops it too.
- UC-perm-4 (unit) A permission or form shown before a `nier serve` restart stays open while the
  agent's hook asks again, and the answer given after the restart reaches the agent; the
  reattached worker keeps its agent key.
- Failure: a permission or form whose agent stopped (its request cancelled, its session dead, or no
  hook back within 2 minutes of a restart) expires: the item closes as `expired`, the thread shows
  a notice naming it and is no longer blocked, and the person can ask the agent to run it again.
