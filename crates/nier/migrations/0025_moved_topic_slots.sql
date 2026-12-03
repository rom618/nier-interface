CREATE TEMP TABLE moved_slot AS
SELECT s.slot AS slot, th.topic_id AS target
FROM slots s
JOIN topics t ON t.id = s.topic_id AND t.state = 'archived' AND t.moved_to_thread IS NOT NULL
JOIN threads th ON th.id = t.moved_to_thread;

UPDATE slots SET topic_id = (SELECT target FROM moved_slot m WHERE m.slot = slots.slot)
WHERE slot IN (
  SELECT MIN(m.slot) FROM moved_slot m
  WHERE NOT EXISTS (SELECT 1 FROM slots s2 WHERE s2.topic_id = m.target)
  GROUP BY m.target
);

UPDATE slots SET topic_id = NULL, pinned = 0
WHERE slot IN (SELECT slot FROM moved_slot)
  AND topic_id IN (SELECT id FROM topics WHERE state = 'archived' AND moved_to_thread IS NOT NULL);

DROP TABLE moved_slot;
