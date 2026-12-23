CREATE INDEX events_queued ON events(thread_id) WHERE kind = 'user_text' AND json_extract(body_json, '$.delivery') = 'queued';
