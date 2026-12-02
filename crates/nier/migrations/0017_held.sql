CREATE TABLE held_messages (
    id INTEGER PRIMARY KEY,
    thread_id INTEGER NOT NULL REFERENCES threads(id),
    text TEXT NOT NULL,
    created INTEGER NOT NULL
);
CREATE INDEX held_by_thread ON held_messages(thread_id, id);
