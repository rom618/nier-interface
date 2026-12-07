ALTER TABLE transcripts ADD COLUMN culled_by TEXT CHECK (culled_by IN ('person', 'agent'));

UPDATE transcripts SET culled_by = CASE WHEN (
    SELECT a.actor FROM sort_applied a, json_each(a.before_json, '$.rows') r
    WHERE a.action = 'cull_session' AND a.undone IS NULL AND a.actor <> 'scan' AND json_extract(r.value, '$.id') = transcripts.id
    ORDER BY a.id DESC LIMIT 1
  ) LIKE 'agent:%' THEN 'agent' ELSE 'person' END
WHERE state = 'culled' AND id IN (
  SELECT json_extract(r.value, '$.id') FROM sort_applied a, json_each(a.before_json, '$.rows') r
  WHERE a.action = 'cull_session' AND a.undone IS NULL AND a.actor <> 'scan'
);
