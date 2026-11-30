ALTER TABLE topics ADD COLUMN model TEXT;

CREATE TABLE sort_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  topic_id INTEGER NOT NULL REFERENCES topics(id),
  state TEXT NOT NULL DEFAULT 'running' CHECK (state IN ('running', 'done', 'failed')),
  folders INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL,
  finished INTEGER
);

CREATE TABLE sort_proposals (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  run_id INTEGER NOT NULL REFERENCES sort_runs(id),
  topic_id INTEGER NOT NULL REFERENCES topics(id),
  action TEXT NOT NULL CHECK (action IN ('area', 'thread_of', 'task', 'archive', 'merge_into', 'rename')),
  target TEXT,
  reason TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'accepted', 'refused', 'failed')),
  applied_note TEXT,
  created INTEGER NOT NULL,
  decided INTEGER,
  UNIQUE (run_id, topic_id)
);
CREATE INDEX sort_proposals_state ON sort_proposals(state);
