CREATE TEMP TABLE misplaced AS
SELECT tr.id AS transcript_id, src.moved_to_thread AS thread_id, th.topic_id AS topic_id
FROM transcripts tr
JOIN topic_folders f ON tr.start_cwd = f.path OR tr.start_cwd LIKE f.path || '/%'
JOIN topics src ON src.id = f.topic_id AND src.moved_to_thread IS NOT NULL
JOIN threads th ON th.id = src.moved_to_thread
WHERE tr.state = 'linked' AND tr.origin = 'terminal'
  AND tr.topic_id = th.topic_id AND tr.thread_id <> src.moved_to_thread
  AND NOT EXISTS (
    SELECT 1 FROM topic_folders f2
    WHERE (tr.start_cwd = f2.path OR tr.start_cwd LIKE f2.path || '/%') AND length(f2.path) > length(f.path)
  );

CREATE TEMP TABLE moved_events AS
SELECT e.id AS event_id, m.thread_id AS thread_id,
  COALESCE((SELECT MAX(x.seq) FROM events x WHERE x.thread_id = m.thread_id), 0)
    + ROW_NUMBER() OVER (PARTITION BY m.thread_id ORDER BY e.ts, e.id) AS seq
FROM events e JOIN misplaced m ON m.transcript_id = e.transcript_id;

UPDATE events SET seq = -id WHERE id IN (SELECT event_id FROM moved_events);

UPDATE events SET
  thread_id = (SELECT me.thread_id FROM moved_events me WHERE me.event_id = events.id),
  seq = (SELECT me.seq FROM moved_events me WHERE me.event_id = events.id)
WHERE id IN (SELECT event_id FROM moved_events);

UPDATE events_fts SET thread_id = (SELECT me.thread_id FROM moved_events me WHERE me.event_id = events_fts.rowid)
WHERE rowid IN (SELECT event_id FROM moved_events);

UPDATE transcripts SET thread_id = (SELECT m.thread_id FROM misplaced m WHERE m.transcript_id = transcripts.id)
WHERE id IN (SELECT transcript_id FROM misplaced);

DROP TABLE moved_events;
DROP TABLE misplaced;
