# Sending is instant

As rom, I want my message to appear and the box to clear the moment I press Enter, so that a cold
worker start never makes the interface feel stuck.

- UC-send-1 (e2e, live) The box clears and the bubble shows before the server answers; on a cold
  topic the bubble shows within 300 ms of Enter and the reply arrives later.
- UC-send-2 (e2e) A failed send says "Not sent: <reason>" with Retry and Edit; Retry re-sends,
  Edit puts the text back in the box and withdraws it.
- Scenario: messages of one thread are delivered strictly in order; "sending" shows only after 1 s.
- Failure: a done or paused thread refuses at once (409); a failed delivery never blocks the next.
