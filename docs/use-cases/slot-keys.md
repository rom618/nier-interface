# Slot keys

As rom, I want to place topics into slots from the keyboard, so that I can manage positions
(including the second row, slots 11-20) without the mouse.

- UC-slots-1 (e2e) `Alt+1..0` moves the open topic to slot 1-10, `Alt+Shift+1..0` to slot 11-20.
  A topic in the target slot swaps places with it; an unslotted topic replaces the occupant (which
  loses its slot). The target slot is pinned, through `PUT /api/slots` and `POST /api/slots/{n}/pin`
  (pinned slots involved are unpinned first, as in the drag swap). Works in the composer; not in a
  modal or outside the chat.
- UC-slots-2 (e2e) The plain key of an EMPTY slot (`1..0`, `Shift+1..0`) opens the topic switcher
  with the line "Slot N is empty: choose the topic that goes here"; choosing a topic places it
  there and opens it; Escape cancels.
- UC-slots-3 (e2e) The same for an empty slot of the second row.
- No clash: `hyprctl binds -j` (2026-12-01) holds no Alt+digit bind on mikaela.
