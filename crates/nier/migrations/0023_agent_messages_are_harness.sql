UPDATE events
   SET kind = 'harness', role = 'system', internal = 1
 WHERE kind = 'user_text'
   AND ltrim(json_extract(body_json, '$.text'), ' ' || char(10)) LIKE '<agent-message%';
