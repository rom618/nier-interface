# Creating topics and threads

A topic or a thread is created from the keyboard in two steps (the name, then the engine) and
appears at once: the server catches up in the background. The topic default engine is what a new
thread of that topic starts on; each thread keeps its own engine afterwards.

## Stories

- As the user, I want to type a name and press Enter to get a new topic, so that starting
  something never needs a form.
- As the user, I want a new thread offered next to the current one, so that a second line of work
  in the same topic is one action away.
- As the user, I want to choose the engine when I create a topic or a thread, so that the work
  starts on the right one without a switch and a restart afterwards.
- As the user, I want the topic's default engine to become the default of its new threads, and to
  change it later without touching the existing threads, so that a topic can move to another
  engine without rewriting its history.
- As the user, I want a new topic or thread to open and take my typing at once, even when the
  server is slow, so that creating never makes me wait.

## Use cases

- UC-new-topic-1 Name then engine: actor the user; trigger Ctrl+K, a name, Enter on "New topic
  <name>"; steps: the switcher shows the engine row (Claude Code preselected), Enter creates; the
  topic opens at once with the box focused; result: a task topic with one thread on that engine.
- UC-new-topic-2 Exact match: when the name matches an existing topic exactly, "New topic" is the
  last entry of the list, never the first.
- UC-new-topic-3 Empty field: "New topic..." with an empty field asks for the name first
  ("Name the new topic"), then continues as UC-new-topic-1.
- UC-new-topic-4 Engine choice: arrows move, digits 1 to 4 pick, a click picks; an engine whose
  model list failed to load and is empty is disabled with the error as tooltip; Back returns to
  the name with the text kept; picking Antigravity makes the topic default and its first thread
  Antigravity, and the topic carries the engine tag in the switcher.
- UC-new-topic-5 Nothing waits: with a slow server the placeholder topic opens and accepts typing
  at once; a message sent meanwhile shows "sending" and goes to the server once the topic exists;
  the local ids are swapped for the real ones (open thread, drafts, remembered thread).
- UC-new-topic-6 Refused: the server refuses (for example the name exists); the placeholder
  disappears, the previous thread comes back, a toast says "Not created: <reason>", and the next
  time the switcher opens it holds the name again. A message sent to the placeholder fails with it.
- UC-new-thread-1 New thread: the first entry of the thread menu; a title then Enter goes to the
  engine step, Enter creates and opens the thread, Esc cancels the naming.
- UC-new-thread-2 A topic with a single thread still has the thread menu, so a thread can be added.
- UC-new-thread-3 A task topic has the thread menu too: New thread shows "This makes <topic> an area that holds several threads" with Confirm and Cancel; Confirm goes on to the name and engine, and creating the thread first turns the topic into an area (`POST /api/topics/{id}/kind`).
- UC-new-thread-4 Default and override: the engine row opens on the topic's default engine;
  picking another engine only changes this thread; a refused creation behaves as UC-new-topic-6
  (the title is back in the field when the menu is opened again).
- UC-engine-default-1 Topic default: the More menu has a group "New threads in this topic" (not
  for Chat); choosing an engine changes the default at once (rolled back with a toast if refused);
  existing threads keep their engine and the next new thread opens preselected on the new default.
