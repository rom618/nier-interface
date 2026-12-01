CREATE TABLE transcripts (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  engine TEXT NOT NULL CHECK (engine IN ('claude-code', 'pi', 'codex')),
  session_id TEXT NOT NULL,
  agent_id TEXT NOT NULL DEFAULT '',
  parent_id INTEGER REFERENCES transcripts(id),
  path TEXT NOT NULL,
  start_cwd TEXT,
  origin TEXT NOT NULL CHECK (origin IN ('nier', 'terminal')),
  state TEXT NOT NULL DEFAULT 'unsorted' CHECK (state IN ('linked', 'unsorted', 'culled', 'private', 'job')),
  cull_reason TEXT,
  topic_id INTEGER REFERENCES topics(id),
  thread_id INTEGER REFERENCES threads(id),
  started INTEGER NOT NULL,
  ended INTEGER,
  title TEXT,
  user_msgs INTEGER NOT NULL DEFAULT 0,
  bytes INTEGER NOT NULL DEFAULT 0,
  first_user TEXT,
  imported_offset INTEGER NOT NULL DEFAULT 0,
  scanned INTEGER NOT NULL,
  UNIQUE (engine, session_id, agent_id)
);
CREATE INDEX transcripts_thread ON transcripts(thread_id, started);
CREATE INDEX transcripts_state ON transcripts(state);
ALTER TABLE events ADD COLUMN transcript_id INTEGER REFERENCES transcripts(id);
CREATE INDEX events_transcript ON events(transcript_id, ts, id);

INSERT OR IGNORE INTO transcripts (engine, session_id, agent_id, path, start_cwd, origin, state, topic_id, thread_id, started, scanned)
SELECT w.engine, w.session_id, '', '', tp.folder, 'nier', 'linked', th.topic_id, w.thread_id, w.started, w.last_activity
FROM workers w JOIN threads th ON th.id = w.thread_id JOIN topics tp ON tp.id = th.topic_id
WHERE w.session_id IS NOT NULL AND w.session_id <> '' AND w.engine IN ('claude-code', 'pi')
ORDER BY w.id;
