CREATE TABLE warmups (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  topic_id INTEGER NOT NULL REFERENCES topics(id),
  session_id TEXT NOT NULL,
  ts INTEGER NOT NULL,
  ok INTEGER NOT NULL,
  cache_read INTEGER NOT NULL DEFAULT 0,
  input INTEGER NOT NULL DEFAULT 0,
  output INTEGER NOT NULL DEFAULT 0,
  reason TEXT
);
CREATE INDEX warmups_session ON warmups(session_id, ts);
