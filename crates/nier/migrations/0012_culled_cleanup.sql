ALTER TABLE transcripts ADD COLUMN culled_at INTEGER;
ALTER TABLE transcripts ADD COLUMN raw_deleted INTEGER;
UPDATE transcripts SET culled_at = CAST(strftime('%s', 'now') AS INTEGER) * 1000 WHERE state = 'culled';
