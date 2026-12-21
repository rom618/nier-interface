# Topic files

Each topic owns two areas, both created by Nier only and named by the topic id (a rename never
touches the disk). The rule: the topic folder holds only the files exchanged between rom and the
agents; builds, temporary work, venvs, data sets and large media live in scratch and are never
backed up.

Topic folder `<topics_dir>/<id>` (default `~/.local/share/nier/topics/<id>`, backed up; the worker's
cwd):

| Path | Holds |
|---|---|
| `in/` | files rom gives (uploads) |
| `out/` | documents, pages, images and small files for rom |
| `pending/` | scripts run only through Nier script items |
| `handoffs/` | Nier's handoffs |
| `.claude/`, `.pi/` | engine project settings |

Scratch `<scratch_dir>/<id>` (`NIER_SCRATCH`, default `~/.cache/nier/topics/<id>`, never backed up):

| Path | Rel prefix | Holds |
|---|---|---|
| `work/` | `work/` | builds, worktrees, venvs, data sets, scripts and plans the agent keeps; lives with the topic |
| `tmp/` | `tmp/` | throwaway files, deleted 30 days after their newest mtime, moved to `trash/` on archive |
| `out/` | `scratch-out/` | large outputs for rom (videos, big images, archives) |

Shared clones `<repos_dir>/<name>` (`NIER_REPOS`, default `~/.cache/nier/repos`): one clone per repository, each topic's worktrees live in its `work/`; Nier never cleans it.
After a merge or a move under an area, and after their undo, every git worktree or repository found in a moved `work/` entry or up to two levels below it gets `git worktree repair`; deeper ones are not repaired; the submodules inside a moved worktree get their `.git` file and `core.worktree` pointed at their new place as absolute paths, on the move and on its undo. A repair that fails is a `WARN worktree <path>: <error>` line in the change's plan or the undo's changes.

`topic_files.rs` owns both areas: `resolve` maps the prefixes `in out pending handoffs` into the
topic folder and `work tmp scratch-out` into scratch, with the same safety checks.

## Stories

- As rom, I want every topic to have a folder I can find by its id, so that a rename never breaks
  paths or running tools.
- As rom, I want to drop files into a topic and open its deliveries from the client, so that I
  never browse the file system for them.
- As rom, I want the agent told where to put what, so that deliveries land in `out/` and scratch
  does not pile up.
- As rom, I want a goal, notes and a docs page on a topic, so that the former README lives with
  the topic and the agent starts with it.

## Use cases

Actor: rom through the client (person auth), unless noted.

- UC-files-1 create a topic. Trigger: `POST /api/topics`. Result: folder `<topics_dir>/<id>` with
  `in out pending handoffs`, scratch `<scratch_dir>/<id>` with `work tmp out`, one `current` row in
  `topic_folders`.
- UC-files-2 rename a topic. Result: the name changes, `topics.folder` and the disk stay.
- UC-files-3 upload into `in/`. Trigger: `PUT /api/topics/{id}/folder/in/{name}`. Main: 201 with
  `{path, size}`. Alternatives: same name 409; `replace=true` overwrites; bad name (slash,
  leading dot, over 200 characters) 400; over `upload_max_bytes` 413; unknown topic 404.
- UC-files-4 unsafe path. Trigger: `GET .../folder/raw?path=` or `POST .../folder/open` with
  `../x`, `/etc/passwd`, a hidden first segment, or a symlink leaving the topic. Result: 400,
  nothing read or opened.
- UC-files-5 browse. Trigger: `GET .../folder?dir=` one of `in out pending work scratch-out
  outputs` (`outputs` is `out` and `scratch-out` together). Result: files newest first (depth 3, at
  most 2000, hidden and symlinks skipped), each with `backed_up` (false for scratch); `raw` and
  `open` take the same rel paths and answer the bytes with the type from the extension, inline,
  with `Content-Security-Policy: sandbox allow-scripts` (scripts run in an opaque origin); over `raw_max_bytes` 413; any other prefix 400.
- UC-files-6 open on the host. Trigger: `POST .../folder/open {path}`. Main: `xdg-open` runs.
  Alternative: no `WAYLAND_DISPLAY` or `DISPLAY` 409; missing file 404.
- UC-files-7 retention. Trigger: the daily task or `POST /api/upkeep/retention {dry_run=true}`.
  Main: each top-level entry of the scratch `tmp/` whose newest mtime (recursive) is over 30 days
  old is deleted (31 days gone, 29 kept); a dry run lists `{topic_id, path, age_days}` and deletes
  nothing. Symlinks are never followed and nothing outside scratch `tmp/` is touched.
- UC-files-8 archiving a topic moves each entry of the scratch `tmp/` into the scratch
  `trash/tmp-<unix ms>/` (nothing is deleted; Nier never empties `trash/`) and keeps `in/`, `out/`,
  `work/` and `scratch-out/`; undo of a recorded archive (`topic_change`, agent API, proposals) moves
  them back. Archive (`POST /api/topics/{id}/archive`, `topic_change` archive, even as a dry run) is
  refused with 409 "a worker of that topic is busy" while a worker of the topic works, has a tool
  open or is stopping, and with 409 when a worker could not be stopped (an open question); the
  workers are stopped before the state changes. The daily run deletes files written into `tmp/` of
  an archived topic later.
- UC-files-9 (client step, e2e) dropping a file on the Files panel shows it in `in/`; an `out/`
  html file opens in a preview; `out/` and `scratch-out/` show together with a "not backed up"
  mark on the scratch ones.
- UC-files-10 topic info. Trigger: `PATCH /api/topics/{id} {goal?, notes?, doc_page?}`. Main:
  fields set, an empty string clears one, absent ones stay. Alternatives: goal over 300
  characters or with a newline, notes over 20 KB, `doc_page` not `<repo>/topics/...md` of a docs
  repo: 400.
- UC-files-11 the worker's bootstrap carries a `## Topic` block: name and id, goal, docs page,
  the layout paragraph, the first 10 open later/check items with the total, notes clipped to
  1500 bytes. The layout paragraph names absolute paths: documents, pages, images and small
  files to `<folder>/out/`; large media or archives to `<scratch>/out/` (named in the reply);
  working files to `<scratch>/work/`; throwaway files to `<scratch>/tmp/` (30 days); never into
  `in/`.
- UC-files-12 merge or thread_of. Main: besides `in out pending`, the scratch `work/` and `out/`
  entries move under `from-<id>/` of the target's scratch; the source's scratch `tmp/` entries go to
  its scratch `trash/tmp-<unix ms>/` (the source is archived, UC-files-8); undo moves everything
  back. `handoffs/` stay.
- UC-files-13 large-file safety net. Trigger: the daily task or `POST /api/upkeep/large
  {dry_run=true}`. Main: any regular file of `large_file_bytes` (50 MB) or more under the topic's
  `out/` moves to scratch `scratch-out/<same path>`. Nothing outside `out/` is looked at, and no
  path with a `.git`, `.venv`, `node_modules` or `target` component, and nothing in a directory
  holding a `.git` entry (a clone or a git worktree), is ever touched (a repo, a virtualenv or a
  build dragged into `out/` stays whole). Symlinks are never followed; an existing target
  is never overwritten (status `skipped: target exists`). The report lists `{topic_id, path, size,
  to, status}`.
