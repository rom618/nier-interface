PRAGMA defer_foreign_keys = ON;

CREATE TABLE topics_new (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL CHECK (kind IN ('area', 'task', 'general')),
  state TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'paused', 'done', 'archived')),
  folder TEXT NOT NULL,
  engine TEXT NOT NULL DEFAULT 'claude-code',
  perm_mode TEXT NOT NULL DEFAULT 'auto',
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL
);
INSERT INTO topics_new SELECT id, name, kind, state, folder, engine, perm_mode, created, updated FROM topics;
DROP TABLE topics;
ALTER TABLE topics_new RENAME TO topics;
