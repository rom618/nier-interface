# Queued messages

As rom, I want a message typed during a turn to wait in Nier and go at turn end, with a way to take
it back or send it now, so that I can correct myself.

Gate: live specs decide whether hold ships on by default (decisions D8).

- UC-queue-1 (live) A message typed during a turn waits in Nier and reaches Claude Code only after
  the turn end line, then gets its answer.
- UC-queue-2 (live) Up takes the last queued message back and it never reaches the transcript.
- UC-queue-3 (live) Ctrl+Enter during a turn reaches Claude Code inside that turn.
- UC-queue-4 (live) With a foreground sub-agent working, the queued message waits for the main turn
  end.
- UC-queue-5 (live) With a background Bash still running, the queued message goes at turn end.
- UC-queue-6 (live) Esc interrupt delivers the queued message right after.
- UC-queue-7 (live) A pi topic behaves as 1 and 2.
- UC-queue-8 (e2e) Up in an empty box takes back the queued message.
- UC-queue-9 (live) Two queued messages keep their order and each arrives once.
- Failure: take-back after the message was sent is 409 "already sent" (toast, text kept as a copy);
  a missed turn end is caught by the sweeper and reported.
