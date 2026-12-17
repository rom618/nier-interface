UPDATE events
   SET source_uuid = 'settled-' || id,
       body_json = json_remove(
         json_set(body_json,
           '$.delivery', 'delivered',
           '$.read_at', (SELECT min(r.ts) FROM events r WHERE r.thread_id = events.thread_id AND r.seq > events.seq AND r.kind IN ('assistant_text', 'tool_call')),
           '$.read_by', 'echo'),
         '$.error', '$.repair', '$.repair_at')
 WHERE kind = 'user_text'
   AND internal = 0
   AND transcript_id IS NULL
   AND source_uuid IS NULL
   AND rewound_at IS NULL
   AND thread_id IN (SELECT id FROM threads WHERE engine = 'agy')
   AND EXISTS (SELECT 1 FROM events r WHERE r.thread_id = events.thread_id AND r.seq > events.seq AND r.kind IN ('assistant_text', 'tool_call'));

UPDATE events
   SET source_uuid = 'settled-' || id
 WHERE kind = 'results'
   AND internal = 0
   AND transcript_id IS NULL
   AND source_uuid IS NULL
   AND rewound_at IS NULL
   AND thread_id IN (SELECT id FROM threads WHERE engine = 'agy')
   AND EXISTS (SELECT 1 FROM events r WHERE r.thread_id = events.thread_id AND r.seq > events.seq AND r.kind IN ('assistant_text', 'tool_call'));
