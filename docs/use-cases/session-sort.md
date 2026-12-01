# Session sort: placing unsorted sessions

## User stories

- As rom, I want sessions that matched no topic folder grouped by the project they started in, so
  that I decide once per project and not once per session.
- As rom, I want a model to propose where each group goes (an existing topic, a new topic, or the
  bin), so that sorting is a review and not a chore.
- As rom, I want to see everything an Accept all would do before it does it, and to undo any
  applied change from the Applied tab, so that bulk sorting is safe.
- As an agent, I want the same routes (scan, propose, read proposals, accept with edits, accept
  all), so that the `session-sort` workflow runs without the web UI.

## Rules in force

- Input rows are `unsorted` terminal sessions only. `job`, `culled`, `linked` and old `private` rows
  and subagent rows never appear in the inputs; a private topic is not listed as a target.
- Group key of a session: the git top-level of its start cwd (walk up for a `.git` directory or
  file, no command, stopping below the home folder); the home folder itself is `home`; anything
  under `~/claude/scratch` is `scratch`; otherwise the start cwd. No start cwd is `unknown`.
- A sort run of kind `sessions` writes `tmp/inputs/index.json` (groups), `topics.json` (every
  topic: id, name, kind, state, goal, doc_page) and one `group-N.json` per group (sessions with id,
  engine, started, ended, user_msgs, bytes, title, first_user) in its scratch topic.
- The worker presses `propose-session-sort` with `data {group, action, target, sessions?, state?}`:
  `attach_session` (target = an existing topic), `new_topic` (target = new name, `state` active
  or paused, default paused) or `cull` (the text is the reason; one-off throwaway work: a quick
  question tied to no subject, under 5 user messages, no files for rom). `sessions` is a list of
  transcript ids when one group is split; one proposal per group and subset per run.
- A group proposal is stored in `sort_proposals` with `subject = session_group`, `group_key`,
  `transcript_ids` (JSON or null for the whole group) and `topic_state`. On accept the sessions are
  those of the group that are still `unsorted` (restricted to the listed ids); none left answers 409.
- Accept goes through `transcript_change` (attach, cull) and `topics::create`; each is a
  `sort_applied` row with the proposal id, so undo works as for any sort change. A `new_topic`
  accept records the attach; undo detaches the sessions and leaves the empty topic.
- `accept-all` takes each pending proposal in id order (of one run when `run_id` is given), lists
  `{proposal_id, action, target, result}`, and a failing proposal is reported without stopping the
  rest. The default is a dry run.
- The topic sort's `first_user_messages` come from the transcripts table (rows of the topic, or
  starting in any folder the topic ever had), and `pages_naming` matches docs pages against every
  `topic_folders` path, not an encoded cwd.

## Use cases

- UC-sort-1 Inputs group by repo top-level; private and job rows are absent from every input file.
- UC-sort-2 Accepting `attach_session` links the group to the topic's first thread and imports it
  into the topic's history; undo returns the rows to `unsorted` and deletes the imported events.
- UC-sort-3 Accepting `new_topic` creates the topic (paused or active as proposed) and attaches;
  `cull` marks the sessions culled with the reason; a split group takes one action per subset.
- UC-sort-7 `accept-all` with `dry_run` true lists every pending proposal and changes nothing;
  with `dry_run` false it applies them and reports failures per line.
- UC-sort-8 is in `agent-api.md` (merge moves files into `from-<id>/`); also checked through an
  accepted proposal.
- UC-sort-9 (client, e2e) Sort screen: group proposals, Accept all with preview, Applied tab with
  Undo. Covered by the client step.

Failure scenarios: a run is going (409), nothing unsorted (400), unknown group, unknown topic, name
already used, a session not in the group (400 when the worker presses the button), a read-only
agent key (403).
