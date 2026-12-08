# Sending is instant

As rom, I want my message to appear and the box to clear the moment I press Enter, so that a cold
worker start never makes the interface feel stuck.

- UC-send-1 (e2e, live) The box clears and the bubble shows before the server answers; on a cold
  topic the bubble shows within 300 ms of Enter and the reply arrives later.
- UC-send-2 (e2e) A failed send says "Not sent: <reason>" with Retry and Edit; Retry re-sends,
  Edit puts the text back in the box and withdraws it.
- Scenario: messages of one thread are delivered strictly in order; "sending" shows only after 1 s.
- Failure: a done or paused thread refuses at once (409); a failed delivery never blocks the next.
- UC-send-4 (unit) My own message reaches the agent exactly as I typed it; any text Nier composes
  on its own (bootstrap, handoff request, script results, Chat route, sort prompt) starts with
  `<nier-app>Sent by the Nier app, not typed by the person.</nier-app>`, so neither the agent nor the
  company permission judge takes it for my words.
- UC-send-5 (unit, live) My clicks in Nier are my words: an answer to a question, a form, a comment
  on Allow, Done or a choice on an item reach the agent unlabelled and written as my answer, so the
  company permission judge accepts the agent citing them as my agreement; script results Nier
  reports follow them with the label.
