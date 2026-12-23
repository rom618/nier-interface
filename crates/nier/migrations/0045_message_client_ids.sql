CREATE TABLE message_client_ids (
  thread_id INTEGER NOT NULL,
  client_id TEXT NOT NULL,
  event_id INTEGER NOT NULL,
  PRIMARY KEY (thread_id, client_id)
);
ALTER TABLE held_messages ADD COLUMN client_id TEXT;
CREATE UNIQUE INDEX held_client_id ON held_messages (thread_id, client_id) WHERE client_id IS NOT NULL;
