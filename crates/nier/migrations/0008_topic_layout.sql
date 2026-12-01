ALTER TABLE topics ADD COLUMN goal TEXT;
ALTER TABLE topics ADD COLUMN notes TEXT;
ALTER TABLE topics ADD COLUMN doc_page TEXT;
ALTER TABLE topics ADD COLUMN private INTEGER NOT NULL DEFAULT 0;
CREATE TABLE topic_folders (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  topic_id INTEGER NOT NULL REFERENCES topics(id),
  path TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL CHECK (kind IN ('legacy', 'current', 'orphan')),
  moved_at INTEGER
);
CREATE INDEX topic_folders_topic ON topic_folders(topic_id);
INSERT OR IGNORE INTO topic_folders (topic_id, path, kind) SELECT id, folder, 'current' FROM topics;
