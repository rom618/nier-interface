ALTER TABLE threads ADD COLUMN read_seq INTEGER NOT NULL DEFAULT 0;

UPDATE threads SET read_seq = COALESCE((SELECT MAX(seq) FROM events WHERE events.thread_id = threads.id), 0);
