# Migrate and open

`nier migrate` moves the old issue folders (`NIER_LEGACY_ISSUES`, no default: `nier migrate` and `nier migrate docs` stop with "NIER_LEGACY_ISSUES is not set" without it) into topic
folders (`<topics_dir>/<id>`), carries Claude Code memory and the trust key with them, and
`nier migrate docs` fixes the old paths written in docs repos. `nier open` and `nier topics` reach the
web routes from a shell. Every path comes from the config and `$HOME`; each user runs the tool on their
own Nier and their own folders.

## Stories

- As rom, I want every old issue folder moved into its topic folder in one safe run, so that history,
  files and worktrees keep working under the new layout.
- As rom, I want a dry run that prints every move and changes nothing, so that I read the plan before
  anything moves.
- As rom, I want the run to refuse while the service, a worker, a tmux session or a shell still uses
  the old folders, so that nothing is moved under a running process.
- As rom, I want old paths in my docs rewritten, except lines about another machine, so that no doc points
  at a folder that is gone.
- As rom, I want `nier open <name>` to print a topic's folder, so that I can work there from a terminal.

## Safety

Only top-level names of a legacy folder are printed. Nothing inside `in/`, `out/` or any directory moved
whole is listed in the output; large files of `out/` are only counted (`LARGE out/: n files, x MB`).
Worktree discovery reads `.git` files and `.git/worktrees/` folders under entries that go to scratch
`work/` (three levels), never inside `in/`, `out/`, `pending/` or `handoffs/`.

## Entry mapping

| Old entry | New place |
|---|---|
| `in/ out/ pending/ handoffs/` | same name in the topic folder (merged entry by entry when the target is not empty) |
| a file of 50 MB or more inside the legacy `out/` | scratch `out/<same path>` (shown as `scratch-out/`) |
| `HANDOFF.md` | topic folder `handoffs/<thread id>/handoff-<mtime ms>.md`, the topic's first thread (created when the topic has none), so its bootstrap reads it |
| `README.md` | text to `topics.notes` (goal and doc page parsed), file to scratch `tmp/README.md` |
| `.claude/ .pi/` | same name at the topic root |
| anything else | scratch `work/<name>` (`<scratch_dir>/<id>/work`) |
| topics named `sort-*` | everything under scratch `tmp/` |

Scratch is `<scratch_dir>/<id>` (`NIER_SCRATCH`, default `~/.cache/nier/topics`). The preflight also
checks that scratch is on the same filesystem as the legacy dir (`st_dev`), because the moves are
renames. Nothing already migrated is relocated: a topic whose folder is the id path is skipped.

## UC-migrate

Actor: rom in a terminal, service stopped.

- UC-migrate-1: `nier migrate --dry-run` prints every check, topic, move, note, repair, memory move,
  orphan, trust and rmdir line and changes nothing (tree, database and `.claude.json` unchanged). Folders not
  yet imported are listed as `IMPORT <name>` only.
- UC-migrate-2: the service answering on `http_addr`, a worker row not dead, a tmux session named `nier-*`,
  a process of this user with its cwd under the legacy dir (pid, comm, cwd printed, a `claude` one
  included, with or without `--only`), or a different filesystem aborts before any move; the cause is
  printed. A `claude` process elsewhere (for example the session that runs the migration from a folder
  outside the legacy dir) does not abort: it only skips the trust step (UC-migrate-7).
- UC-migrate-3: entries are mapped as in the table; `topics.folder` becomes the id path, the old path
  stays as a `legacy` row, the new one is `current`; goal, notes and doc page are stored when the topic had
  none; item texts and notes with old paths are rewritten; the emptied legacy dir is removed. No topic is
  marked private. Files of 50 MB or more in the legacy `out/` land in scratch `out/`; the dry run prints
  only their count and size.
- UC-migrate-4: a second run changes nothing. A half-moved topic (both folders exist) resumes entry by
  entry. A name clash in the target aborts that topic only, untouched, and the run ends with a failure
  exit code.
- UC-migrate-5: git worktrees found under the scratch `work/` get `git worktree repair` and `git status`
  works there, also when their repository moved with them (next to them, in a sibling folder or deeper);
  a repository found there with linked worktrees gets `git worktree repair`, so its worktrees outside the
  moved tree follow it. A worktree whose repository is neither in place nor moved is a `WARN`.
- UC-migrate-6: Claude Code `memory/` of a project dir whose sessions started in a legacy folder (or a
  subfolder) moves to the project dir named for the new path; a file that exists on both sides stays as
  `<name>.legacy.md`, identical files are dropped.
- UC-migrate-7: `projects[<topics_dir>]`, `projects[<scratch_dir>]` and `projects[<repos_dir>]` (workers get the last two as `--add-dir`, which asks for trust too) get `hasTrustDialogAccepted = true` in `.claude.json` (key
  order and other keys kept, temp file then rename, re-read after 5 s). Before the first write a copy
  of the file goes to `<.claude.json>.before-nier-<unix ms>` next to it (`BACKUP` line; never
  overwritten, none when the three keys are already there). An absent file is created, without a copy. `nier migrate trust [--dry-run]` does only this
  and refuses (`TRUST refused` with the pids, failure exit code, file and copy untouched) while any
  `claude` process of this user runs, whatever its cwd. At the end of a full `nier migrate`, if such a
  process runs, the moves stay done, the trust write is skipped and the run prints `TRUST skipped: N
  claude process(es) running (pid ...); run `nier migrate trust` once they are closed` and exits 0
  (a dry run prints `TRUST would be skipped: ...`). `--only` never writes trust and prints the same hint.
- UC-migrate-7b: at each `nier serve` start (so after `nier update apply`, which restarts it), a folder among the three that is neither trusted nor under a trusted parent is written the same way when no `claude` process runs; otherwise a `WorkerStartBlocked` bug names the folders. A Claude Code worker start is refused (409, same message) while the topics or scratch folder is untrusted, until `nier migrate trust` has run, instead of hanging on the trust dialog. The repos folder never blocks a start (an install that updates gets it only after the shared repos feature, with workers running): each Claude Code worker start creates it and, when it is untrusted and no `claude` process runs, trusts it the same way; while a `claude` process runs it starts the worker without it as `--add-dir` and reports a `ReposUntrusted` bug.
- UC-migrate-8: a project or pi dir whose folder no longer exists gets an archived topic named after the
  folder (`orphan` folder row); its memory moves; the next transcript scan links its sessions.
- UC-migrate-9: `nier migrate docs [--dry-run] <repo>...` rewrites mapped paths line by line; lines that
  name another device (the comma list `NIER_DOCS_OTHER_HOSTS`, none when unset; `work` in it also catches `work:`, `(work)`, `[work]`, `work user`, `work account`) and `machines/<other host>.md`
  pages are printed as `MANUAL` and left alone. Nothing is committed. A path of an entry that goes to
  scratch (for example `<name>/plan.md`) is rewritten to the scratch work path, written `~/.cache/nier/topics/<id>/work/plan.md`
  in the tilde form.

## nier open and nier topics

- UC-open-1: `nier open <name> --create` makes the topic when no name matches and prints its folder
  (`--print-path` prints only the folder).
- UC-open-2: an unknown name without `--create` exits 1; a name matching several topics exits 1 and lists
  them; matching is exact, then case-insensitive, then (without `--create`) by substring.
- UC-open-3: a topic with a warm Nier worker prints its folder, warns on stderr and exits 3.
- `nier topics [--needs-you]` lists topics with open and blocking item counts.
