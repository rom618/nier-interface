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
