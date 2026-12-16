# Sending is instant

As rom, I want my message to appear and the box to clear the moment I press Enter, so that a cold
worker start never makes the interface feel stuck.

- UC-send-1 (e2e, live) The box clears and the bubble shows before the server answers; on a cold
  topic the bubble shows within 300 ms of Enter and the reply arrives later.
- UC-send-2 (e2e) A failed send says "Not sent: <reason>" with Retry and Edit; Retry re-sends,
  Edit puts the text back in the box and withdraws it.
- Scenario: messages of one thread are delivered strictly in order; "sending" shows only after 1 s.
- UC-send-3 (e2e) A message the server accepted but has not typed into the agent yet says "queued"
  after 1 s, while one still on its way to the server says "sending"; if Nier restarts before the
  delivery, the message becomes "Not sent: Nier restarted before delivery" with Retry and Edit.
- Failure: a done or paused thread refuses at once (409); a failed delivery never blocks the next.
- UC-send-4 (unit) My own message reaches the agent exactly as I typed it; any text Nier composes
  on its own (bootstrap, handoff request, script results, Chat route, sort prompt) starts with
  `<nier-app>Sent by the Nier app, not typed by the person.</nier-app>`, so neither the agent nor the
  company permission judge takes it for my words.
- UC-send-5 (unit, live) My clicks in Nier are my words, and only mine: an answer to a question, a form,
  a comment on Allow, Done or a choice on an item reach the agent unlabelled and contain only the option
  label I clicked or the text I typed, with a number (`question #N`, `item #N`) for what it answers. The
  agent's own question or item text, and script results Nier reports, go just before it as a separate
  `<nier-app>` labelled message, and my part follows alone as a plain message, so the company permission
  judge accepts the agent citing my choice as my agreement and never accepts agent words as mine.
- UC-send-6 (unit, live) My multi-line or long message reaches a Claude Code agent as the plain text I
  typed, not as a `<pasted_content>` block that the company judge does not read as my words: Nier types
  it line by line (Ctrl+J between lines, Enter once at the end) and pastes only its own labelled text and
  short single lines. The echo still matches it, so it shows once.
- UC-send-7 (e2e `disk.spec.ts`) While the disk is full the server refuses my send at once with 507
  `disk full: N MB free on <path>`; the message stays in the thread marked "not sent: disk full…" with
  Retry and Edit, and a line (`#diskBanner`) says "Disk full: N MB free on <path>" in the warning colour
  (tooltip: exact bytes). Under 5 GB it only warns ("Disk almost full"). When space is back the line goes
  and Retry works. Settings says "not healthy, disk full (N free)" instead of "not reachable" when
  `/api/health` answers 503.

## Delivery ticks and quiet repair

As rom, I want each message to show whether the agent got it, so that I never wonder if a message was lost,
and I want Nier to fix a lost Enter by itself, so that a red message means the agent really never read it.

- UC-send-10 (e2e `conversation.spec.ts`, unit `delivery.test.ts`) Each of my messages shows one state:
  queued, sending, sent (tmux accepted it), read (the agent's transcript echoed it), answered (an agent
  text came after it) or not delivered (red, with Resend and Edit). Ticks carry aria-labels "Sent", "Read
  by the agent" and "Answered".
- UC-send-11 (unit, live) A skill command such as `/dataviz hi` counts as read when Claude Code records
  its command line: Nier rebuilds `/dataviz hi` from the command name and arguments and claims it like an
  echo. Without it the message would turn red although the agent started the skill.
- UC-send-12 (unit) A message delivered while a form of the thread was open counts as read, by reaction, at
  the first agent text or tool call after it. Messages merged into one echo are all read.
- UC-send-13 (unit, live `delivery.spec.ts`) Text typed into the agent's box whose Enter was lost is
  repaired 30 s after delivery with one Enter, and is read within about 70 s. A message never repaired
  while a turn is in progress, a tool call is open or the disk is full.
- UC-send-14 (unit) When the box is empty, the repair sends the message once more through the thread's
  delivery lane; when the box holds other text, nothing is sent and the message turns red at once (Nier
  never submits text it did not write). An engine whose box cannot be read counts as empty.
- UC-send-15 (unit) If no echo comes 30 s after the repair, the message turns red: "not delivered: the
  agent never read it", with the usual Retry and Edit. Each repair is logged.
- UC-send-16 (unit) Each red message sends exactly one MessageNotDelivered bug event (one Ciel issue
  through a shared fingerprint, one event per message, outside the hourly limit) with thread, topic, event
  and the repair that was tried.
