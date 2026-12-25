---
name: item-triage
description: Sorts the user's open Nier items: closes the dead ones, hands agent work to agents, asks the user only about the rest. For "sort my todos", "clean up items".
compatibility: python3, a Nier agent key (NIER_AGENT_KEY in a Nier worker, else ~/.config/nier/agent-key)
---

# Item triage

Shrinks the user's Later list to what only the user can do and still wants. Read
[reference/precedents.md](reference/precedents.md) before the first verdict. A local overlay
skill named `item-triage` (outside this plugin), when the machine has one, adds that user's own
precedents and how to publish the page: read it too, its rules win.

`T` is `scripts/triage.py` in this skill's base directory, run by its full path (`T -h`; in
PowerShell, `python "<full path>" -h`). It
only calls Nier's agent routes, through the `nier` skill's `scripts/agent-client.py`
(`NIER_AGENT_CLIENT` overrides the path).

## When to use

The user says "sort my todos", "clean up my items", "go through the open items", "too many
items", or a topic's Later list has grown past about 10 items for the user. Also run the close
pass (steps 1 to 3) on one topic before ending a long session there.

Not for: items of another machine's Nier (hand them to that machine's session), imported TODO
lines still open in their file and La Poste messages (only the user closes them; list them in
the reply).

## Steps

1. `T list > items.json` (in the topic's scratch `tmp/`): the user's open items (owner person),
   with topic name and status, age in days and kind. `T list --topic X` for one topic.
2. Check live what can be checked (repo, deploy, file, service, logs), with up to 3 sub-agents
   for a big list. An item already done closes as `done` with what proves it.
3. Give every item one verdict (the table below), in `verdicts.json`:
   `{"<id>": {"v": "<verdict>", "why": "<one line for the user>", ...}}`. Write the `why` as the
   user reads it: plain words, no ids or paths unless needed.
4. Apply the sure verdicts at once, without asking: `T apply verdicts.json` (dry run), read
   it, then `--apply`. Sure means `done`, `test`, `step`, `meta`, `dup`, `agent`, `move`.
5. What is left (`keep`, `ask`, and `close` when it is a judgement call) goes to the user once:
   - with a page publisher (the overlay names one): `T page verdicts.json <topic folder>/out/triage.html`,
     publish it, and point one `check-this` item at it. Folded sections are applied as suggested
     unless the user ticks otherwise; only `keep` and `ask` are open;
   - without one: ask with forms (AskUserQuestion, at most 4 questions per form, one per item,
     options `do now`, `later`, `drop`, `done already`), and say the `close` suggestions apply
     unless the user objects in the reply.
6. When the user answers: build `state.json` (the publisher's saved ticks, or from the forms
   `{"tri:d<id>": "now|later|drop|done", "tri:n<id>": "<note>"}`), then
   `T apply verdicts.json --state state.json` (dry run, then `--apply`). Answers win over
   verdicts: drop and done close, later keeps, now keeps a user-only item and hands the rest to
   its topic's agent with the user's note quoted.
7. Reply with counts per verdict and the few user-only items left, each in one line. A dropped
   item that looked important (deadline, security) is named once, closed anyway: the user decides.

## Verdicts, in order (the first that fits wins)

| v | When | What `T apply` does |
|---|---|---|
| `done` | Already true live (merged, deployed, file gone, the user did it) | close, note says what proves it |
| `test` | Asks the user to test, try, open, look, report, confirm, review a change or "tell me if it works" | close: the user tests in normal use and reports what breaks |
| `step` | A step of a live conversation, stale once that turn passed: "count the wires", "wait 4 h", "if X differs send a photo", "close the app so I can...", shopping-page checks | close |
| `meta` | About Nier or the session itself: close item N, restart or reopen Nier, review a list the agent will send, tick a page | close; an item the agent can close itself, it closes |
| `dup` | Same need as another open item (`"into": id`) | close, note names the kept one |
| `agent` | An agent can do it: a command, an edit, a deploy, a cleanup, a lookup, or the user only because a guard or permission blocked the agent (`"text"` optional, rewritten for the agent) | close, add the same text with owner agent in the same topic |
| `move` | Belongs to another topic (`"topic": id`) | move it there |
| `other` | About another machine or run on another machine that has its own Nier | leave open, list it; that machine's session takes it over |
| `close` | Optional, cosmetic, nice-to-have, an idea with no decision pending, a dormant topic, an errand the user does without a reminder, stale (over 3 weeks with nothing waiting on it) | close with the `why` |
| `reword` | Still needed but the text is stale (`"text"`) | update the text, then treat as `keep` |
| `keep` | Only the user can do it and it is concrete: a physical act, a secret only they hold, a purchase, a sign-in, a real terminal for sudo with no run-script path | stays open |
| `ask` | A decision only the user can make (product direction, what to keep, money) | stays open, asked in step 5 |

Doubt between `close` and `keep`: `close`. Users who ran this triage dropped more than the agent
proposed, including items with a deadline and security chores.

## Never

- Never turn a closed item into a new item for the user, and never leave them a "close this
  yourself" item: what an agent cannot close goes in the reply, one line.
- Never keep or dispatch a `test` item, even reworded.
- Never reopen what the user dropped unless they say so.
- Notes on every close: `item-triage <date>: <why>`, so a later run and the user can find them.
