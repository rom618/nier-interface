UPDATE events
   SET source_uuid = 'settled-' || id
 WHERE kind = 'user_text'
   AND internal = 0
   AND transcript_id IS NULL
   AND source_uuid IS NULL
   AND ts < 1796163600000;
