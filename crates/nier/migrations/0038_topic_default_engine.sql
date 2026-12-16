ALTER TABLE topics ADD COLUMN default_engine TEXT NOT NULL DEFAULT 'claude-code';
UPDATE topics SET default_engine = COALESCE(
  (SELECT t.engine FROM threads t WHERE t.topic_id = topics.id AND t.archived = 0 ORDER BY t.created DESC, t.id DESC LIMIT 1),
  'claude-code');
