ALTER TABLE threads ADD COLUMN engine TEXT NOT NULL DEFAULT 'claude-code';
UPDATE threads SET engine = (SELECT engine FROM topics WHERE topics.id = threads.topic_id);
ALTER TABLE topics DROP COLUMN engine;
