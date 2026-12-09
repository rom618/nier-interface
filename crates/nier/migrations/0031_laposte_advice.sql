ALTER TABLE laposte_messages ADD COLUMN advice TEXT;
ALTER TABLE laposte_messages ADD COLUMN send_thread_id INTEGER REFERENCES threads(id) ON DELETE SET NULL;
