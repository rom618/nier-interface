CREATE INDEX events_last_line ON events(thread_id, id) WHERE transcript_id IS NULL AND internal = 0 AND rewound_at IS NULL AND kind IN ('user_text', 'assistant_text', 'button');
CREATE INDEX events_activity ON events(thread_id, ts) WHERE internal = 0 AND kind IN ('user_text', 'assistant_text', 'button');
