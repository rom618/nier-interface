# Topic export and import

`nier export` writes whole topics (every thread, event, item, transcript row, folder file and
Claude Code transcript file) into one tar; `nier import` adds them to another Nier instance with
new ids. Each user runs the commands on their own machine; paths come from the config and `$HOME`.

## Stories

- As the user, I want to move two topics to Nier on another machine with the whole conversation, so that
  work continues there without losing history, items, files or the ability to resume a session.
- As the user, I want a dry run of the import that prints the old to new id table and writes nothing, so
  that I read the plan first.
- As the user, I want the import to refuse when the same bundle is already there, so that a repeated run
  never makes a second copy or corrupts the first.

## Use cases

- UC-export-1 Export: actor rom; `nier export --topic 1 --topic 3 --out b.tar`; the tar holds
  `manifest.json` (source host, home, topics dir, scratch dir, projects dir, migration, build), the
  rows of every table listed in the README, the topic folders, and the transcript files.
- UC-export-2 Export refused: a worker of one of the topics runs (409 text, exit 1) unless `--force`;
  the output file exists; a topic id does not exist.
- UC-export-3 Scratch: `--with-scratch` also bundles `scratch/<id>/`; without it scratch stays out. When that scratch holds git worktrees (a `.git` file pointing into `worktrees/`), one `WARN` line per topic gives their count: their commits stay in the source clone and the copied `.git` file still points to it, so push their branches and recreate them with `git worktree add` after import.
- UC-export-4 Missing transcript file: a warning line, the row and its events are still exported.
- UC-import-1 Import: the service is stopped; every row is inserted with new ids in one write
  transaction, foreign keys, JSON id lists and paths remapped, files copied without overwriting, a
  table old id to new id printed for topics and threads.
- UC-import-2 Dry run: the same run inside a transaction that is rolled back; no file written.
- UC-import-3 Refusals: the service answers; the migration of bundle and database differ; the bundle
  was imported before (a topic with the same creation time and name, a transcript key or an event
  uuid exists); nothing changes.
- UC-import-4 Name clash: a topic with the same name but another creation time gets the name
  `<name>-imported`.
- UC-import-5 Resume: dead worker rows carry the session ids, the transcript files sit in the project
  folder named for the new topic folder with their `cwd` lines rewritten, so a later `--resume` finds them.

## Limits

Only Claude Code transcript files are bundled; pi and codex rows are imported without their file.
`cwd` is rewritten only at the top level of a jsonl line; paths inside event bodies and tool inputs
keep the source form. A failed run after the database commit cannot happen (files are copied before
the commit and removed again if copying fails). Deleting the source topics is a separate step.
