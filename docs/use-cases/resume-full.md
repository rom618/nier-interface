# Back to the full context after a swap

As rom, I want to see where an idle swap restarted a conversation from a summary, and to bring the
full context back in one click when the summary is not enough, so that a long topic does not
silently lose what it knew.

- UC-resume-1 (unit) A `marker` event of kind `swap` (`session_id`, `context_tokens`) draws as a
  divider with its stored text ("Restarted from a summary" or "Restarted from the record (the previous agent wrote no summary)") and the time.
- UC-resume-2 (unit) Only the latest swap marker of the open thread, with a `session_id`, on an
  engine with `resume`, carries "Resume full context (~N k tokens)" (no count when the backend gave
  none). A click calls `POST /api/threads/{id}/resume-full`; 202 toasts "Resuming with the full
  context", a 409 toasts its reason ("Not resumed: ...").
- UC-resume-3 (unit) After an engine change (marker of kind `engine`), no swap before it keeps its
  button, and a swap marker written on another engine than the conversation's current one carries
  none: a session of one engine is never resumed on another.
- Alternatives: earlier swap markers, history views, the phone (read-only) and engines without
  `resume` (pi) show the line without the button.
