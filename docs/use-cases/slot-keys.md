# Slot keys

As rom, I want to switch to and place topics in slots from the keyboard, so that I can manage
positions (including the second row, slots 11-20) without the mouse.

Rule (rom, 2026-12-02): Alt switches, Ctrl places. Hyprland binds only SUPER and SUPER+SHIFT on
digits, so Alt+digit and Ctrl+digit are free (checked 2026-12-02). Keys use `e.code` (Digit0-9).

- UC-slots-1, UC-slots-1b (e2e, live) `Ctrl+1..0` places the open topic in slot 1-10, `Ctrl+Shift+1..0` in slot
  11-20. A topic in the target slot swaps places with it; an unslotted topic replaces the occupant
  (which loses its slot). The target slot is pinned, through `PUT /api/slots` and
  `POST /api/slots/{n}/pin` (pinned slots involved are unpinned first, as in the drag swap). Works
  in the composer; not in a modal, only in the chat view.
- UC-slots-2 (e2e) The plain key of an EMPTY slot (`1..0`, `Shift+1..0`) opens the topic switcher
  with the line "Slot N is empty: choose the topic that goes here"; choosing a topic places it
  there and opens it; Escape cancels.
- UC-slots-3 (e2e) The same for an empty slot of the second row.
- UC-slots-5 (live) A plain digit typed in the composer types the digit and switches nothing.
- UC-slots-4 (e2e, live) `Alt+1..0` switches to slot 1-10, `Alt+Shift+1..0` to slot 11-20, from
  anywhere: while typing in the box and with a modal open (the modal closes first). Not during
  triage. The typed draft stays.
- Failure: Alt+digit on an empty slot opens the switcher for it as the plain key does; Ctrl+digit in
  a modal does nothing.
