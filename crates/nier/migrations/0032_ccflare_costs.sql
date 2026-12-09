CREATE TABLE ccflare_costs (
  kind TEXT NOT NULL CHECK (kind IN ('day', 'model')),
  conversation TEXT NOT NULL,
  part TEXT NOT NULL,
  window_start INTEGER NOT NULL,
  account_pct REAL NOT NULL,
  eur REAL NOT NULL,
  models TEXT NOT NULL DEFAULT '',
  version REAL NOT NULL DEFAULT 0,
  fetched_at INTEGER NOT NULL,
  PRIMARY KEY (kind, conversation, part, window_start)
);
