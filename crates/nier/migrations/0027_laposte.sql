ALTER TABLE items ADD COLUMN lane TEXT CHECK (lane IN ('soon'));
ALTER TABLE items ADD COLUMN laposte_mid TEXT;

CREATE TABLE laposte_convs (
    topic_id INTEGER PRIMARY KEY REFERENCES topics(id) ON DELETE CASCADE,
    thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    session_id TEXT NOT NULL UNIQUE,
    conv TEXT,
    created INTEGER NOT NULL
);

CREATE TABLE laposte_messages (
    mid TEXT PRIMARY KEY,
    card_id INTEGER REFERENCES items(id) ON DELETE SET NULL,
    topic_item_id INTEGER REFERENCES items(id) ON DELETE SET NULL,
    decided TEXT CHECK (decided IN ('send', 'later')),
    send_topic_id INTEGER REFERENCES topics(id) ON DELETE SET NULL,
    forwarded_event_id INTEGER,
    processed INTEGER NOT NULL DEFAULT 0,
    created INTEGER NOT NULL,
    updated INTEGER NOT NULL
);
