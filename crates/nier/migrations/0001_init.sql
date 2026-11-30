CREATE TABLE topics (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL CHECK (kind IN ('area', 'task', 'general')),
  state TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'paused', 'done')),
  folder TEXT NOT NULL,
  engine TEXT NOT NULL DEFAULT 'claude-code',
  perm_mode TEXT NOT NULL DEFAULT 'auto',
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL
);

CREATE TABLE threads (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  topic_id INTEGER NOT NULL REFERENCES topics(id),
  parent_thread_id INTEGER REFERENCES threads(id),
  title TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'paused', 'done')),
  depth INTEGER NOT NULL DEFAULT 0 CHECK (depth <= 2),
  created INTEGER NOT NULL
);
CREATE INDEX threads_topic ON threads(topic_id);

CREATE TABLE events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  seq INTEGER NOT NULL,
  ts INTEGER NOT NULL,
  kind TEXT NOT NULL,
  role TEXT NOT NULL,
  body_json TEXT NOT NULL,
  internal INTEGER NOT NULL DEFAULT 0,
  source_uuid TEXT UNIQUE,
  UNIQUE (thread_id, seq)
);
CREATE INDEX events_visible ON events(thread_id, internal, seq);

CREATE VIRTUAL TABLE events_fts USING fts5(text, thread_id UNINDEXED, topic_id UNINDEXED, tokenize = 'unicode61');

CREATE TABLE workers (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  engine TEXT NOT NULL,
  session_id TEXT,
  tmux_name TEXT NOT NULL,
  token_hash TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('starting', 'warm', 'stopping', 'dead')),
  started INTEGER NOT NULL,
  last_activity INTEGER NOT NULL
);
CREATE UNIQUE INDEX workers_one_live ON workers(thread_id) WHERE state <> 'dead';

CREATE TABLE pending (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id INTEGER NOT NULL REFERENCES threads(id),
  worker_id INTEGER REFERENCES workers(id),
  kind TEXT NOT NULL CHECK (kind IN ('permission', 'question')),
  payload_json TEXT NOT NULL,
  created INTEGER NOT NULL,
  hook_lost INTEGER NOT NULL DEFAULT 0,
  answered INTEGER,
  answer_json TEXT,
  answered_by_session TEXT
);
CREATE INDEX pending_open ON pending(answered);

CREATE TABLE sessions (
  id_hash TEXT PRIMARY KEY,
  user TEXT NOT NULL,
  device TEXT NOT NULL,
  created INTEGER NOT NULL,
  last_seen INTEGER NOT NULL
);

CREATE TABLE bugs (
  fingerprint TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  first INTEGER NOT NULL,
  last INTEGER NOT NULL,
  count INTEGER NOT NULL,
  reported INTEGER NOT NULL DEFAULT 0
);
