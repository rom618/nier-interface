CREATE TABLE app_logs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  at INTEGER NOT NULL,
  level TEXT NOT NULL,
  component TEXT NOT NULL,
  ids TEXT NOT NULL DEFAULT '{}',
  msg TEXT NOT NULL,
  fields TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX app_logs_at ON app_logs (at);

CREATE TABLE app_log_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  stream TEXT NOT NULL,
  shipped_upto INTEGER NOT NULL DEFAULT 0
);
INSERT INTO app_log_state (id, stream, shipped_upto) VALUES (1, lower(hex(randomblob(6))), 0);
