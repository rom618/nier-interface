# La Poste inside Nier

As rom at work, I want new La Poste messages to reach me inside Nier (a desktop notification and a
card in Chat) instead of La Poste's white popup, and I want them to reach a topic's agent only when I
click, so that colleagues' messages land in the right topic and no agent acts on one by itself.

Company only: on with `NIER_LAPOSTE=on` (`deploy/work.env.example`); unset or `off`, Nier never
connects to La Poste and nothing below exists. Protocol: La Poste's local socket, `laposte-ipc/1`
(`services/laposte/`). Live checks of 2026-12-08: see the end.

- UC-laposte-1 (integration, e2e) While Nier holds La Poste's sorting role, a new message becomes a
  card in Chat (sender and machine, type, text, attachments with sizes) and a desktop notification
  (`notify-send`); only once the notification is up does Nier tell La Poste the message was shown
  (`popup.shown`). The card suggests a topic: the topic La Poste's own suggestion names, else the
  route cards' similar-topic match. Nothing reaches any worker before a click.
- UC-laposte-7 (integration, e2e) A card waiting to be sorted needs rom now: it is a blocking
  item, so Chat turns amber (a dot on the Chat button), the card counts with what blocks rom and
  sits under Blocked on you in Other topics, Nier's own "Chat needs you" notification fires, and a
  click on any of them opens Chat with the card in view. Sorting, Later or Reply clears it. Agents
  still never see it. Migration 0030 made the cards already open blocking. A card delivered to a topic
  (UC-laposte-3) is blocking too: the slot of its topic, the topic lists and `nier topics --needs-you`
  show it until Send to the agent or Dismiss closes it (migration 0037 for the cards already open).
- UC-laposte-8 (unit, integration, e2e) Each new message (a Chat card, never a reply La Poste
  delivers straight to a topic, UC-laposte-3, and never a conversation transfer) is shown to Haiku
  once: Nier sends it the sender, the type, the text (first 2000 characters) and the list of active
  topics (id, name, kind, goal) with their open threads (id, title), and asks for one line of JSON
  `{topic_id, thread_id, new_topic_name, reason}` (`services/laposte/advice.rs`). The card does not
  wait: it shows at once, and "Suggestion: <topic> › <thread> — <reason>" (or "new topic <name>")
  appears when the answer comes, with Send there as the main button (Enter on the card does the
  same); Other topic…, New topic, Later and Reply stay. Send there is Send to <topic> with that
  thread: La Poste delivers to the topic's address as before and Nier files the message in the
  chosen thread (`laposte_messages.send_thread_id`). An answer that is not that JSON, names a topic
  or thread that does not exist or is closed, or takes more than 10 s gives no suggestion; the card
  works as before. The answer, or its absence, is kept per message (`laposte_messages.advice`,
  migration 0031), so a card back from Later shows it again (re-checked against the topics) and
  Haiku is never asked twice for the same message. Privacy: the call is a throwaway Claude Code
  worker (`--model haiku`, no tools, no MCP, no hooks, its session file deleted after), started
  like every worker with the same Claude Code account; the message goes nowhere else (no new
  service, no key of its own). Cost: one Haiku turn per new message. Measured on 2026-12-09 with
  the same flags (`claude -p`, one-line prompt): 11.5 k input tokens of Claude Code's own context
  (system prompt with tools off, the person's CLAUDE.md and instructions; written to the 1 h prompt
  cache, so a second message within the hour reads most of it from cache), about 0.1 k output
  tokens, 1.6 s; the message and the topic list add about 0.5 to 2 k input tokens.
- UC-laposte-2 (integration, e2e) Send to <topic> (or Other topic… through the switcher, or New
  topic with a name) sorts the message to that topic's La Poste address (`popup.decide` deliver,
  thread followed 7 days) and, once La Poste delivers it there, Nier pastes it to the topic's
  worker as a `<nier-app>`-labelled message that quotes the sender and the whole La Poste block
  (attachments are paths on disk). Later puts it back in La Poste for 1 hour. Reply… answers the
  sender (unattributed: the answer comes back to Chat). A conversation transfer offers only Later
  and Reply: it opens in a terminal with `laposte deliver <short>`.
- UC-laposte-3 (integration, e2e) A message La Poste delivers straight to a topic (an answer to
  what the topic sent, or a later message of a followed thread) becomes a card in that topic, a
  `later` item with `lane = soon` (the lanes migration puts it in Soon) and `laposte_mid` set. It
  waits for Send to the agent (same labelled message), Reply… (from the topic's address, so the
  answer comes back to the topic) or Dismiss. Agents never see these items: not in `topic_items`,
  the bootstrap, the agent API, nor closable by a worker. A topic's agent that runs `laposte send`
  in its own shell sends "from a terminal" (workers are not children of the topic's relay), so La
  Poste gives the answer to sorting; Nier sends it to that topic the same way (`popup.decide`
  deliver, thread followed 7 days), no Chat card: the answer's thread (`show` header « fil LP-… »)
  matches the receipt « Déposé · n° LP-… » in a tool result of that topic's threads.
- UC-laposte-4 (integration, e2e) "Send La Poste message" in a topic's menu sends from the topic's
  address (recipient from La Poste's address book, or `moi`, `#team`); the thread gets a notice
  "La Poste · you sent to ...". The answer comes back to the topic (UC-laposte-3).
- UC-laposte-5 (unit, integration) Every topic except Chat and archived ones has its own address
  from the start, before it sends anything, so colleagues and other sessions can reach it: a
  `nier laposte-relay` child process registered as Claude Code with session id
  `nier:<instance>:<thread id>`, no folder, so La Poste never opens a terminal for it. Registered
  when Nier reaches La Poste at start, when a topic is created or unarchived, and by a sweep every
  minute; archiving a topic stops its process and unarchiving gives back the same address. The
  address survives worker swaps and Nier restarts (same session id, same La Poste conversation).
- UC-laposte-6 (engine tests) With `NIER_LAPOSTE=on` every Claude Code and pi worker starts with
  `LAPOSTE_NO_MOD=1` and `LAPOSTE_MOD=auto`: La Poste's Claude Code mod and hooks stay out of
  workers, so nothing is ever typed into one and test workers do not show up in La Poste.
- Failure: La Poste's popup already open: Nier retries every 5 s (Chat says so). La Poste down:
  retried every 2 s, messages wait in La Poste. A protocol other than 1 or any answer Nier does
  not understand: Nier lets go of the role for good and Chat says La Poste's popup sorts again.
  Nier quits or crashes: the socket closes and the popup opens within a second; an undecided
  message stays in La Poste, nothing is lost. La Poste also closes the topics' addresses a few
  seconds later (their process is gone); a message sent to one meanwhile is kept in La Poste's box
  ("gardé en boîte", no terminal opened, `laposte inbox`) and is not fetched by Nier at its next
  start, which reopens the same addresses: `laposte deliver <n°> --conv <id>` hands it over. Without La Poste's change U1 (branch
  `feat/laposte-hote-nier`), La Poste still launches its popup about 3 times a minute while Nier
  holds the role, each one exits at once (no window) and `laposte doctor` shows "Popup :
  plantages répétés"; that launch also resets the 5 s arming, so a click may wait 5 s more.

Live checks, 2026-12-08 (La Poste daemon 2.1.11 without U1, Claude Code 2.1.339, test instance with
Haiku workers, only messages from rom to rom's own Nier topics; no colleague was written to):

- Nier held the sorting role (`/api/laposte` live) for the whole run; no window appeared
  (`hyprctl clients` polled every 0.25 s) and La Poste's journal has no popup launch.
- Two topics registered as `moi/djhy` "Nier · lp-live-a" and `moi/xxmm` "Nier · lp-live-b", with no
  folder. A sent to B from Nier: B got a Soon card, no worker started, La Poste tracked it
  "remis". A reply from a terminal (`laposte reply`) came back to A as a Soon card; Send to the
  agent pasted it labelled to A's worker (the Haiku agent did not act on it) and La Poste tracked
  it "traité". Dismissing the other cards also gave "traité".
- Nier stopped: the popup role was free at once (a `hello` as popup was accepted); restarted: the
  same `djhy` and `xxmm` came back, the open card was not duplicated.
- Not checked live, and why: a new message as a Chat card, its click and the popup coming back
  with it. La Poste never puts a person's own messages in its sorting (`popup.rs` `pending()`:
  `from_person != me`) and refuses `moi` alone, so this needs a colleague's message. The fake La
  Poste daemon of `tests/laposte.rs` covers it with La Poste's wire types.
