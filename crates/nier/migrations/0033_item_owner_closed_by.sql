ALTER TABLE items ADD COLUMN owner TEXT NOT NULL DEFAULT 'person' CHECK (owner IN ('person', 'agent'));
ALTER TABLE items ADD COLUMN closed_by TEXT CHECK (closed_by IN ('person', 'agent', 'nier'));

UPDATE items SET owner = 'agent'
WHERE kind = 'later' AND state IN ('open', 'selected') AND thread_id IS NULL AND source_file IS NULL AND laposte_mid IS NULL AND pending_id IS NULL;

UPDATE items SET closed_by = CASE
    WHEN closed_line LIKE 'done by the agent:%' OR closed_line LIKE 'closed by the agent:%' THEN 'agent'
    WHEN closed_line IN ('expired', 'sorted elsewhere', 'sent to the agent') OR closed_line LIKE 'La Poste changed:%' THEN 'nier'
    ELSE 'person' END
WHERE state IN ('closed', 'dismissed');

CREATE INDEX items_ended ON items(updated) WHERE state IN ('closed', 'dismissed');
