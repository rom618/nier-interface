ALTER TABLE threads ADD COLUMN model TEXT;
ALTER TABLE threads ADD COLUMN effort TEXT;
UPDATE threads SET model = (SELECT model FROM topics WHERE topics.id = threads.topic_id), effort = (SELECT effort FROM topics WHERE topics.id = threads.topic_id) WHERE engine = 'claude-code';
ALTER TABLE topics DROP COLUMN model;
ALTER TABLE topics DROP COLUMN effort;
