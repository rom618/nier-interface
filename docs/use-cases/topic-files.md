# Topic files

Each topic owns one folder, `<topics_dir>/<id>` (default `~/.local/share/nier/topics/<id>`),
created by Nier only. The folder name never changes, so renames, merges and moves do not touch
the disk.

| Path | Holds |
|---|---|
| `in/` | files rom gives (uploads) |
| `out/` | deliveries for rom |
| `pending/` | scripts run only through Nier script items |
| `handoffs/` | Nier's handoffs |
| `work/` | the agent's working files |
| `tmp/` | scratch, deleted 30 days after its newest mtime |
| `.claude/`, `.pi/` | engine project settings |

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
  `in out work tmp pending handoffs`, one `current` row in `topic_folders`.
- UC-files-2 rename a topic. Result: the name changes, `topics.folder` and the disk stay.
- UC-files-3 upload into `in/`. Trigger: `PUT /api/topics/{id}/folder/in/{name}`. Main: 201 with
  `{path, size}`. Alternatives: same name 409; `replace=true` overwrites; bad name (slash,
  leading dot, over 200 characters) 400; over `upload_max_bytes` 413; unknown topic 404.
- UC-files-4 unsafe path. Trigger: `GET .../folder/raw?path=` or `POST .../folder/open` with
  `../x`, `/etc/passwd`, a hidden first segment, or a symlink leaving the topic. Result: 400,
  nothing read or opened.
- UC-files-5 browse `out/`. Trigger: `GET .../folder?dir=out`. Result: files newest first (depth
  3, at most 2000, hidden and symlinks skipped); `raw` answers the bytes with the type from the
  extension, inline, with `Content-Security-Policy: sandbox`; over `raw_max_bytes` 413.
- UC-files-6 open on the host. Trigger: `POST .../folder/open {path}`. Main: `xdg-open` runs.
  Alternative: no `WAYLAND_DISPLAY` or `DISPLAY` 409; missing file 404.
- UC-files-7 retention. Trigger: the daily task or `POST /api/upkeep/retention {dry_run=true}`.
  Main: each top-level `tmp/` entry whose newest mtime (recursive) is over 30 days old is deleted
  (31 days gone, 29 kept); a dry run lists `{topic_id, path, age_days}` and deletes nothing.
  Symlinks are never followed and nothing outside `tmp/` is touched.
- UC-files-8 archiving a topic empties `tmp/` at once and keeps `in/` and `out/`; the daily run
  also empties `tmp/` of archived topics.
- UC-files-9 (client step, e2e) dropping a file on the Files panel shows it in `in/`; an `out/`
  html file opens in a preview.
- UC-files-10 topic info. Trigger: `PATCH /api/topics/{id} {goal?, notes?, doc_page?}`. Main:
  fields set, an empty string clears one, absent ones stay. Alternatives: goal over 300
  characters or with a newline, notes over 20 KB, `doc_page` not `<repo>/topics/...md` of a docs
  repo: 400.
- UC-files-11 the worker's bootstrap carries a `## Topic` block: name and id, goal, docs page,
  the layout paragraph, the first 10 open later/check items with the total, notes clipped to
  1500 bytes.
