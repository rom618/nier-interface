# Which topic needs me

As rom, I want to tell my topics apart at a glance and to know which ones wait for me and since
when, even when the window is in the background, so that I answer the oldest first and never
leave a reply unread for hours.

- UC-attention-1 (unit) A slot's tooltip says the topic, its state and how long it has waited
  ("ciel: your turn for 12m"), then the open thread's title, or the topic goal when the thread is
  named like the topic. The age shows in the slot when it is 100 px wide or more and on the phone;
  the title shows as a second line in one-row mode when the slot is 130 px wide or more.
- UC-attention-2 (unit) The waiting age is computed, never stored: oldest open blocking item for a
  topic that needs you; else the last assistant line in the client of each unread thread (the
  topic's last activity when the thread is not loaded). A working or idle topic has none.
- UC-attention-3 (unit) The topic switcher has a "Your turn" group between "Needs you" and
  "Working": topics with an unread reply and nothing blocking or working, oldest waiting first.
- UC-attention-4 (unit) Desktop app: a notification when a topic becomes "needs you" (once, again
  only after it was cleared) and when an unread reply has waited the chosen minutes (once per
  reply). A click focuses the window and opens the topic.
- UC-attention-5 (e2e waiting.spec) What waits on me opens its conversation: a slot or a switcher
  row of a topic that needs me, a topic heading under Blocked on you, a needs-you notification and
  a blocked row in Other topics open the exact thread it waits in with its form selected and in
  view. The amber count on the Other topics chip does the same across the other topics. Oldest
  first; clicking again while that thread is on screen goes to the next one, then wraps. A blocked
  row's chevron still folds it open to answer in place.
- Alternatives: no notification for the topic on screen while the window has focus, nor later for
  what was seen then; nothing for what already waited when the app started; none for paused, done
  or archived topics; none in the web or phone build or in read-only mode; Settings, Notifications
  turns them off or picks 5, 10 or 30 minutes (default on, 10).
