-- no-transaction
PRAGMA foreign_keys = OFF;
BEGIN;

CREATE TABLE topics_new (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL CHECK (kind IN ('area', 'task', 'general', 'chat')),
  state TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'paused', 'done', 'archived')),
  folder TEXT NOT NULL,
  engine TEXT NOT NULL DEFAULT 'claude-code',
  perm_mode TEXT NOT NULL DEFAULT 'auto',
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  model TEXT,
  goal TEXT,
  notes TEXT,
  doc_page TEXT,
  private INTEGER NOT NULL DEFAULT 0,
  effort TEXT
);
INSERT INTO topics_new (id, name, kind, state, folder, engine, perm_mode, created, updated, model, goal, notes, doc_page, private, effort)
  SELECT id, name, kind, state, folder, engine, perm_mode, created, updated, model, goal, notes, doc_page, private, effort FROM topics;
DROP TABLE topics;
ALTER TABLE topics_new RENAME TO topics;

CREATE TABLE items_new (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL CHECK (kind IN ('question', 'permission', 'script', 'check', 'decision', 'later', 'proposal', 'route')),
  text TEXT NOT NULL,
  short TEXT NOT NULL,
  topic_id INTEGER REFERENCES topics(id),
  thread_id INTEGER REFERENCES threads(id),
  blocking INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'selected', 'closed', 'dismissed')),
  choice TEXT,
  note TEXT,
  choices_json TEXT,
  allow_other INTEGER NOT NULL DEFAULT 1,
  pending_id INTEGER REFERENCES pending(id),
  cmd TEXT,
  name TEXT,
  what TEXT,
  sudo INTEGER NOT NULL DEFAULT 0,
  body TEXT,
  source_file TEXT,
  source_line INTEGER,
  source_text TEXT,
  run_state TEXT,
  exit_code INTEGER,
  log_path TEXT,
  closed_line TEXT,
  closed_fail INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  result_json TEXT,
  target_topic_id INTEGER REFERENCES topics(id)
);
INSERT INTO items_new (id, kind, text, short, topic_id, thread_id, blocking, state, choice, note, choices_json, allow_other, pending_id, cmd, name, what, sudo, body, source_file, source_line, source_text, run_state, exit_code, log_path, closed_line, closed_fail, created, updated, result_json)
  SELECT id, kind, text, short, topic_id, thread_id, blocking, state, choice, note, choices_json, allow_other, pending_id, cmd, name, what, sudo, body, source_file, source_line, source_text, run_state, exit_code, log_path, closed_line, closed_fail, created, updated, result_json FROM items;
DROP TABLE items;
ALTER TABLE items_new RENAME TO items;
CREATE INDEX items_topic ON items(topic_id, state);
CREATE UNIQUE INDEX items_source ON items(source_file, source_text) WHERE source_file IS NOT NULL AND state IN ('open', 'selected');
COMMIT;
PRAGMA foreign_keys = ON;
