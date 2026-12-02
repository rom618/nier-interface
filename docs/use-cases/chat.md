# Chat, the free conversation

As rom, I want a conversation outside any topic for quick questions, that routes real work to the
right topic only when I agree.

- UC-chat-1 (live) A quick question is answered in Chat with no route card.
- UC-chat-2 (live) Topic work gets a "Send to <topic>" card, nothing reaches that topic before the
  click, one click delivers it and its worker answers.
- UC-chat-3 (e2e) `c` (not typing) and Alt+C open Chat.
- UC-chat-4 (live) Not now on a route card sends nothing to the topic.
- Failure: Not now sends nothing; propose-route from a non-Chat worker is 400; Chat never takes a
  slot and is hidden from the switcher.
