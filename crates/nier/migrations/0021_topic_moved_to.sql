ALTER TABLE topics ADD COLUMN moved_to_thread INTEGER REFERENCES threads(id);

UPDATE topics SET moved_to_thread = (
  SELECT CASE a.action
    WHEN 'merge_into' THEN json_extract(a.before_json, '$.into_thread')
    ELSE (SELECT MIN(json_extract(j.value, '$.id')) FROM json_each(a.before_json, '$.threads') j WHERE json_extract(j.value, '$.depth') = 0)
  END
  FROM sort_applied a
  WHERE a.topic_id = topics.id AND a.undone IS NULL AND a.action IN ('thread_of', 'merge_into')
  ORDER BY a.applied DESC LIMIT 1
)
WHERE state = 'archived'
  AND NOT EXISTS (SELECT 1 FROM threads t WHERE t.topic_id = topics.id);

UPDATE topics SET moved_to_thread = NULL
WHERE moved_to_thread IS NOT NULL AND NOT EXISTS (SELECT 1 FROM threads t WHERE t.id = topics.moved_to_thread);

CREATE TEMP TABLE misplaced AS
SELECT tr.id AS transcript_id, src.moved_to_thread AS thread_id, th.topic_id AS topic_id
FROM transcripts tr
JOIN topic_folders f ON tr.start_cwd = f.path OR tr.start_cwd LIKE f.path || '/%'
JOIN topics src ON src.id = f.topic_id AND src.moved_to_thread IS NOT NULL
JOIN threads th ON th.id = src.moved_to_thread
WHERE tr.state = 'linked' AND tr.origin = 'terminal'
  AND tr.topic_id = th.topic_id AND tr.thread_id <> src.moved_to_thread
  AND NOT EXISTS (SELECT 1 FROM events e WHERE e.transcript_id = tr.id)
  AND NOT EXISTS (
    SELECT 1 FROM topic_folders f2
    WHERE (tr.start_cwd = f2.path OR tr.start_cwd LIKE f2.path || '/%') AND length(f2.path) > length(f.path)
  );

UPDATE transcripts SET thread_id = (SELECT m.thread_id FROM misplaced m WHERE m.transcript_id = transcripts.id)
WHERE id IN (SELECT transcript_id FROM misplaced);

DROP TABLE misplaced;
