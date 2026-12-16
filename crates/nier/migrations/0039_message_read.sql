UPDATE events
SET body_json = json_set(body_json, '$.read_at', ts, '$.read_by', 'echo')
WHERE kind = 'user_text' AND source_uuid IS NOT NULL AND transcript_id IS NULL AND json_extract(body_json, '$.read_at') IS NULL;
