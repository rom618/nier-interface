# Permission prompts and questions

As rom, I want permission prompts and questions to give me what Claude Code does, so that I decide
with full information.

- UC-ask-1 (live) AskUserQuestion shows as a real form with tabs and options and the chosen answers
  reach Claude Code; UC-ask-1b the same at phone width.
- UC-ask-2 (live) "Chat about this" denies the form with the message and the agent answers in the
  chat.
- UC-ask-3 (live) A form answered with the mouse only.
- UC-perm-1 (live) An Edit permission shows the diff; Allow always means the next edit asks nothing.
- UC-perm-2 (live) Deny with a comment: the transcript tool result carries the comment.
- UC-perm-3 (e2e) An edit permission shows a colored diff.
- Scenario: the Allow always label names the rule (domain, command prefix); /permissions lists the
  rules with Remove and the mode.
- Failure: removing a rule restarts an idle worker so it applies; a comment on Allow reaches the
  running turn; a mode other than auto on a pi topic (pi approves every tool) is 409, and so is
  switching a topic in such a mode to pi.
