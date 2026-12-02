CREATE TABLE perm_rules (
  id INTEGER PRIMARY KEY,
  topic_id INTEGER NOT NULL REFERENCES topics(id),
  rule_json TEXT NOT NULL,
  created INTEGER NOT NULL
);
CREATE INDEX perm_rules_topic ON perm_rules(topic_id);
