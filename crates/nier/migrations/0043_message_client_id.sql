ALTER TABLE events ADD COLUMN client_id TEXT;
CREATE UNIQUE INDEX events_client_id ON events (thread_id, client_id) WHERE client_id IS NOT NULL;
