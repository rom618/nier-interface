UPDATE events
   SET internal = 1
 WHERE kind = 'user_text'
   AND json_extract(body_json, '$.text') LIKE '<bash-input>%</bash-input>'
   AND EXISTS (
     SELECT 1 FROM events p
      WHERE p.thread_id = events.thread_id
        AND p.kind = 'user_text'
        AND p.seq < events.seq
        AND p.seq >= events.seq - 5
        AND json_extract(p.body_json, '$.text') = '!' || substr(json_extract(events.body_json, '$.text'), 13, length(json_extract(events.body_json, '$.text')) - 25)
   );
UPDATE events
   SET body_json = json_set(body_json, '$.text', '!' || substr(json_extract(body_json, '$.text'), 13, length(json_extract(body_json, '$.text')) - 25))
 WHERE kind = 'user_text'
   AND internal = 0
   AND json_extract(body_json, '$.text') LIKE '<bash-input>%</bash-input>';
UPDATE events
   SET kind = 'shell_output',
       role = 'tool',
       body_json = (
         SELECT json_object(
           'stdout', CASE WHEN o > 0 AND oc > o THEN substr(t, o + 13, oc - o - 13) ELSE '' END,
           'stderr', CASE WHEN e > 0 AND ec > e THEN substr(t, e + 13, ec - e - 13) ELSE '' END,
           'cwd', NULL)
           FROM (SELECT t, instr(t, '<bash-stdout>') AS o, instr(t, '</bash-stdout>') AS oc, instr(t, '<bash-stderr>') AS e, instr(t, '</bash-stderr>') AS ec
                   FROM (SELECT json_extract(events.body_json, '$.text') AS t))
       )
 WHERE kind = 'user_text'
   AND (json_extract(body_json, '$.text') LIKE '<bash-stdout>%' OR json_extract(body_json, '$.text') LIKE '<bash-stderr>%');
