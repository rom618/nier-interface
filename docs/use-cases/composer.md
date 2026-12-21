# Composer and keys

As rom, I want the composer to behave like Claude Code's prompt, so that my habits work.

- UC-composer-1 Ctrl+C with text clears the box (kept for recovery, Up recovers); empty and working
  interrupts; with a selection it copies.
- UC-composer-2 Cleared drafts and the last sent text come first in the Up recall list.
- UC-composer-3 Ctrl+S stashes the text; it returns after the next send or on Ctrl+S in an empty box.
- UC-composer-4 Ctrl+R searches the prompt history; Ctrl+F finds in the conversation (n of m, Enter
  next, Shift+Enter previous, Esc closes).
- UC-composer-5 Alt+Up and Alt+Down outside the box jump between your own messages.
- UC-composer-6 "?" in an empty box opens Help.
- UC-composer-7 "/" after a space opens the slash menu; Tab takes the top match. Ctrl+] then a
  character moves the caret to its next occurrence.
- UC-composer-8 "ultrathink" shows a tag; ":name:" turns into the emoji.
- UC-composer-12 (e2e, live) Like a terminal (rom, 2026-12-08: « taper des choses lorsque la fenetre nier a le
  focus le met directement dans la textbox »): a character typed while the focus is outside any field,
  with no window or menu open, focuses the box and lands at the end of the text, first key included;
  Ctrl+V there pastes into the box (an image attaches). Named keys (Enter, Esc, Tab, arrows, F-keys),
  Ctrl and Alt shortcuts, Space on a focused button, "?" with an empty box (Help), a question's own
  keys and the rail's j/k keep their meaning; c, g and t act only where no message box is shown.
- Failure: Ctrl+C never clears the box while text is selected.

## Typing while a form is open

As rom, I want a form never to cut into what I am typing, and a message I send to win over a waiting form, so
that I never have to answer or refuse a form just to say something else.

- UC-takeover-1 A form shown takes the place of the box (rom, 2026-12-19: "its annoying to switch from one to
  the other"): the box and its meta line are hidden, the form takes the focus, the draft stays and comes back
  when the form closes. "Chat about this" is the way to write instead of answering.
- UC-takeover-2 Sending a message to a thread closes every open form of that thread before the message is
  stored. A hook form (permission, AskUserQuestion) is denied with "The person wrote a message instead of
  answering this form. Read it next, before anything else; ask again only if it still applies."; its item
  closes as "overtaken by your message" and a notice appears. This is not a refusal. The message is never held:
  it is pasted right after the deny.
- UC-takeover-3 A button question (no hook) is closed the same way and its text goes to the agent as labelled
  context of the message. The client removes closed forms at once; when the send fails they come back with a
  toast saying why.
- UC-takeover-4 While the person types in a thread, a form arriving for it stays hidden until 15 s pass with
  no draft-changing keystroke (rom, 2026-12-19); a form already on screen stays. Sending closes hidden forms too. The desktop
  notification waits until the form is shown.
- UC-takeover-5 (e2e, live) The agent asks a form, the person sends "stop, use green instead", the form
  closes as overtaken and the agent's first reply addresses the message.
- UC-takeover-6 !shell commands and skill commands close forms like any message; the native server commands
  /compact and /clear answer 409 "answer or close the form first" while a form is open and close nothing.

## Forms stay in their thread

- UC-takeover-7 (unit, e2e) A form shows only in the thread that asked it; its answer state belongs to that
  thread (rom, 2026-12-21, "Own session only (Recommended)": "A question appears only in the session that
  asked it. The other sessions of the topic show a small 'question waiting in plan_infra' mark you can click
  to go there."). The slot dot, the slot tooltip and the desktop notifications still count every thread of the
  topic.
- UC-takeover-8 (unit, e2e) The other threads of the topic show one line above the card (above the box when no
  form is open here): "Question waiting in <thread>", or "Questions waiting in <thread> and N more" when
  several threads wait (N counts threads, not items). Its tooltip lists every waiting thread. A click opens
  the thread of the oldest waiting form with that form selected. The mark does not count forms held while the
  person types, and it stays when this thread has a form of its own.
