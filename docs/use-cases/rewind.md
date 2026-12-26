# Esc matrix and rewind

As rom, I want Esc to do in Nier what it does in Claude Code, and Esc Esc to rewind the
conversation, so that a wrong turn can be undone.

Esc, first match wins: close the menu; close the modal; leave the agent view; with a prompt shown
select Deny on a permission or clear the selection on a question; while working interrupt (text in
the box stays); in shell mode with an empty box leave shell; Esc Esc idle with text clears the box
(kept for recovery); Esc Esc idle and empty opens Rewind; else blur.

- UC-esc-1 (e2e) Esc Esc with text clears the box.
- UC-esc-2 (e2e) Esc while working interrupts and keeps the text.
- UC-rewind-1 (live) After rewinding to before "remember B" the worker answers A when asked what it
  was told to remember last.
- Scenario: pick a message, dry run says how many later messages leave, Restore applies, the text
  goes to the box. Conversation only, never files (decision D2).
- Scenario: after the rewind the worker restarts with the kept messages and the thread's handoff
  written before the rewound part, so earlier context is not lost. A handoff written after the
  rewind is used at the next restarts like any other; only those of the rewound part are left out.
- Failure: rewind while the agent works, a prompt is open or a message is still being delivered is
  409; Copy to box only changes nothing.
