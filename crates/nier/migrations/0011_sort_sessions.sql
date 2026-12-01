PRAGMA defer_foreign_keys = ON;

CREATE TABLE sort_proposals_new (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  run_id INTEGER NOT NULL REFERENCES sort_runs(id),
  topic_id INTEGER REFERENCES topics(id),
  subject TEXT NOT NULL DEFAULT 'topic' CHECK (subject IN ('topic', 'session_group')),
  group_key TEXT,
  transcript_ids TEXT,
  topic_state TEXT,
  action TEXT NOT NULL CHECK (action IN ('area', 'thread_of', 'task', 'archive', 'merge_into', 'rename', 'attach_session', 'new_topic', 'cull')),
  target TEXT,
  reason TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'accepted', 'refused', 'failed')),
  applied_note TEXT,
  created INTEGER NOT NULL,
  decided INTEGER,
  CHECK ((subject = 'topic' AND topic_id IS NOT NULL) OR (subject = 'session_group' AND group_key IS NOT NULL))
);
CREATE TEMP TABLE sort_proposals_keep AS SELECT * FROM sort_proposals;
CREATE TEMP TABLE sort_proposals_seq AS SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'sort_proposals'), 0) AS seq;
DROP TABLE sort_proposals;
ALTER TABLE sort_proposals_new RENAME TO sort_proposals;
INSERT INTO sort_proposals (id, run_id, topic_id, subject, action, target, reason, state, applied_note, created, decided)
  SELECT id, run_id, topic_id, 'topic', action, target, reason, state, applied_note, created, decided FROM sort_proposals_keep ORDER BY id;
UPDATE sqlite_sequence SET seq = MAX(seq, (SELECT seq FROM sort_proposals_seq)) WHERE name = 'sort_proposals';
DROP TABLE sort_proposals_keep;
DROP TABLE sort_proposals_seq;
CREATE INDEX sort_proposals_state ON sort_proposals(state);
CREATE UNIQUE INDEX sort_proposals_topic_run ON sort_proposals(run_id, topic_id) WHERE subject = 'topic';
CREATE UNIQUE INDEX sort_proposals_group_run ON sort_proposals(run_id, group_key, COALESCE(transcript_ids, '')) WHERE subject = 'session_group';
