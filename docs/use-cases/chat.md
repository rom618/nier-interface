# Chat, the free conversation

As rom, I want a conversation outside any topic for quick questions, that routes real work to the
right topic only when I agree.

- UC-chat-1 (live) A quick question is answered in Chat with no route card.
- UC-chat-2 (live) Topic work gets a "Send to <topic>" card, nothing reaches that topic before the
  click, one click delivers it and its worker answers.
- UC-chat-3 (e2e) `c` (not typing) and Alt+C open Chat.
- UC-chat-4 (live) Not now on a route card sends nothing to the topic.
- UC-chat-5 (unit) A card for a new topic whose name or words are close to an active topic says
  "Similar: <topic>, send there?" and "Send to <topic>" sends it there instead; nothing new is made.
- UC-chat-6 (unit) Edit puts the message in a box on the card; Send sends the edited text. Send
  elsewhere opens the topic switcher ("Send this message to which topic?") and sends it to the
  pick (with the edited text when editing).
- UC-chat-7 (unit) `nier serve` makes Chat at start and `GET /api/chat` only reads it; while it
  answers 404 the Chat button is disabled ("Chat is not available yet") and no error toast shows.
- Failure: Not now sends nothing; propose-route from a non-Chat worker is 400; Chat never takes a
  slot and is hidden from the switcher.
