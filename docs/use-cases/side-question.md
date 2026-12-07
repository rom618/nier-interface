# Side questions and the background list

As rom, I want /btw to answer a quick question without disturbing the session, and the agents
column to list background shells.

- UC-btw-1 (live) After "my cat is Miso", /btw asks the name and the overlay says Miso; the main
  session file gets no new line.
- UC-btw-2 (e2e) /btw shows the overlay (Esc, Space or Enter close; c copies).
- Scenario: a background shell is listed running, then done after its notification; stopping a
  shell from Nier is not offered.
- Scenario: the answer comes from a throwaway interactive fork of the session (Claude Code
  `--resume --fork-session`, never `-p`); the fork is stopped and its files deleted after the answer.
- Failure: no session yet is 409; an engine without fork (pi) has no side questions (409); over
  120 s is 504 and the fork is stopped.
