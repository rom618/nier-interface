ALTER TABLE items ADD COLUMN task_state TEXT CHECK (task_state IN ('todo', 'run'));
ALTER TABLE items ADD COLUMN progress INTEGER;
ALTER TABLE items ADD COLUMN task_note TEXT;
ALTER TABLE items ADD COLUMN during_item INTEGER;

CREATE TABLE item_links (item_id INTEGER NOT NULL, after_id INTEGER NOT NULL, PRIMARY KEY (item_id, after_id));
CREATE INDEX item_links_after ON item_links(after_id);
INSERT INTO item_links (item_id, after_id) SELECT id, after_item FROM items WHERE after_item IS NOT NULL;

CREATE TABLE thread_task_items (thread_id INTEGER NOT NULL, num INTEGER NOT NULL, item_id INTEGER NOT NULL, PRIMARY KEY (thread_id, num));
CREATE INDEX thread_task_items_item ON thread_task_items(item_id);

CREATE TEMP TABLE migrated_tasks AS
SELECT t.id AS old_id,
       (SELECT max(COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'items'), 0), COALESCE((SELECT max(id) FROM items), 0))) + row_number() OVER (ORDER BY t.id) AS item_id,
       trim(substr(t.text, 1, instr(t.text || char(10), char(10)) - 1)) AS head
FROM thread_tasks t JOIN threads h ON h.id = t.thread_id
WHERE t.state <> 'removed';

CREATE TEMP TABLE task_calls AS
SELECT e.id AS event_id, e.thread_id AS thread_id, json_extract(e.body_json, '$.id') AS tool_id
FROM events e
WHERE e.kind = 'tool_call' AND e.thread_id IN (SELECT thread_id FROM thread_tasks) AND json_extract(e.body_json, '$.name') IN ('TaskCreate', 'TodoWrite', 'update_steps');
CREATE INDEX temp.task_calls_tool ON task_calls(tool_id);

INSERT INTO items (id, kind, text, short, topic_id, thread_id, choices_json, state, owner, origin, closed_line, closed_by, task_state, progress, task_note, event_id, created, updated)
SELECT m.item_id, 'later', t.text,
       CASE WHEN length(m.head) > 80 THEN substr(m.head, 1, 80) || '...' ELSE m.head END,
       h.topic_id, t.thread_id, '[{"id":"done","label":"Done"}]',
       CASE t.state WHEN 'done' THEN 'closed' ELSE 'open' END,
       'agent', 'task',
       CASE t.state WHEN 'done' THEN 'done by the agent: ' || substr(m.head, 1, 80) END,
       CASE t.state WHEN 'done' THEN 'agent' END,
       CASE t.state WHEN 'run' THEN 'run' ELSE 'todo' END,
       t.progress, t.note,
       (SELECT c.event_id FROM task_calls c WHERE c.tool_id = t.created_by AND c.thread_id = t.thread_id LIMIT 1),
       t.created,
       CASE t.state WHEN 'done' THEN COALESCE(t.done_at, t.updated) ELSE t.updated END
FROM migrated_tasks m JOIN thread_tasks t ON t.id = m.old_id JOIN threads h ON h.id = t.thread_id
ORDER BY t.id;

INSERT INTO thread_task_items (thread_id, num, item_id)
SELECT t.thread_id, t.num, m.item_id FROM migrated_tasks m JOIN thread_tasks t ON t.id = m.old_id;

DROP TABLE task_calls;
DROP TABLE migrated_tasks;
