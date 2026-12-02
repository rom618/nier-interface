# Proposals that apply, moving a thread

As rom, I want accepting a proposal to do it, so that a split or a new thread is one click.

- UC-split-1 (live) The agent proposes a split, one click creates both topics.
- UC-split-2 (e2e) A proposal card shows what Accept will do (preview).
- UC-thread-1 (live) An accepted thread proposal adds the thread and opening it starts a worker.
- UC-move-1 (live) Move to topic moves the thread after a dry run and Undo brings it back.
- UC-move-2 (live) A moved conversation keeps its history and its worker still remembers what was said, also after Undo.
- Failure: a proposal that cannot apply stays open and shows the error; moving the only thread of a
  topic is refused (merge instead); moving a working thread or one with an open prompt is 409.
