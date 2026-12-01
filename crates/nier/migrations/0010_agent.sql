CREATE TABLE agent_keys (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  hash TEXT NOT NULL UNIQUE,
  scope TEXT NOT NULL CHECK (scope IN ('read', 'write')),
  created INTEGER NOT NULL,
  last_used INTEGER,
  revoked INTEGER
);
CREATE UNIQUE INDEX agent_keys_live_name ON agent_keys(name) WHERE revoked IS NULL;

CREATE TABLE sort_applied (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  proposal_id INTEGER REFERENCES sort_proposals(id),
  action TEXT NOT NULL,
  topic_id INTEGER,
  target TEXT,
  before_json TEXT NOT NULL,
  after_json TEXT NOT NULL,
  actor TEXT NOT NULL,
  applied INTEGER NOT NULL,
  undone INTEGER
);
CREATE INDEX sort_applied_topic ON sort_applied(topic_id);

CREATE TABLE agent_writes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  key_name TEXT NOT NULL,
  route TEXT NOT NULL,
  status INTEGER NOT NULL,
  summary TEXT NOT NULL,
  applied_id INTEGER REFERENCES sort_applied(id)
);
CREATE INDEX agent_writes_ts ON agent_writes(ts);
