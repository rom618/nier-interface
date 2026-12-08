# Slot keys

As rom, I want to switch to and place topics in slots from the keyboard, so that I can manage
positions (including the second row, slots 11-20) without the mouse.

Rule (rom, 2026-12-02): Alt switches, Ctrl places. Since 2026-12-08 (rom: « Alt+chiffre ») a plain
digit is a character like any other: typed anywhere in the window it goes to the message box
(`composer.md`, UC-composer-12), so switching is Alt+digit only. Hyprland binds only SUPER and SUPER+SHIFT on
digits, so Alt+digit and Ctrl+digit are free (checked 2026-12-02). Keys use `e.code` (Digit0-9).

- UC-slots-1, UC-slots-1b (e2e, live) `Ctrl+1..0` places the open topic in slot 1-10, `Ctrl+Shift+1..0` in slot
  11-20. A topic in the target slot swaps places with it; an unslotted topic replaces the occupant
  (which loses its slot). The target slot is pinned, through `PUT /api/slots` and
  `POST /api/slots/{n}/pin` (pinned slots involved are unpinned first, as in the drag swap). Works
  in the composer; not in a modal, only in the chat view.
- UC-slots-2 (e2e) The key of an EMPTY slot (`Alt+1..0`, `Alt+Shift+1..0`) opens the topic switcher
  with the line "Slot N is empty: choose the topic that goes here"; choosing a topic places it
  there and opens it; Escape cancels.
- UC-slots-3 (e2e) The same for an empty slot of the second row.
- UC-slots-5 (e2e, live) A plain digit types the digit in the composer and switches nothing, also when
  the focus was outside the box.
- UC-slots-4 (e2e, live) `Alt+1..0` switches to slot 1-10, `Alt+Shift+1..0` to slot 11-20, from
  anywhere: while typing in the box and with a modal open (the modal closes first). Not during
  triage. The typed draft stays.
- Failure: Ctrl+digit in
  a modal does nothing.
