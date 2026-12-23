ALTER TABLE items ADD COLUMN not_before INTEGER;
ALTER TABLE items ADD COLUMN after_item INTEGER;
ALTER TABLE items ADD COLUMN woken_at INTEGER;

CREATE TABLE item_wakes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  topic_id INTEGER NOT NULL,
  thread_id INTEGER NOT NULL,
  items_json TEXT NOT NULL,
  ts INTEGER NOT NULL
);
CREATE INDEX item_wakes_ts ON item_wakes(ts);
