PRAGMA defer_foreign_keys = ON;

CREATE TABLE sort_runs_new (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  topic_id INTEGER REFERENCES topics(id),
  state TEXT NOT NULL DEFAULT 'running' CHECK (state IN ('running', 'done', 'failed')),
  folders INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL,
  finished INTEGER,
  kind TEXT NOT NULL DEFAULT 'full'
);
INSERT INTO sort_runs_new (id, topic_id, state, folders, created, finished) SELECT id, topic_id, state, folders, created, finished FROM sort_runs;
DROP TABLE sort_runs;
ALTER TABLE sort_runs_new RENAME TO sort_runs;
