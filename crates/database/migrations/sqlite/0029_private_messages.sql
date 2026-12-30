CREATE TABLE private_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    sender_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    recipient_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    content TEXT NOT NULL CHECK (length(content) BETWEEN 1 AND 5000),
    created_at TEXT NOT NULL,
    is_read BOOLEAN NOT NULL DEFAULT FALSE CHECK (is_read IN (TRUE,FALSE)),
    CHECK (sender_id <> recipient_id)
);
CREATE INDEX messages_sent ON private_messages(sender_id,recipient_id,id);
CREATE INDEX messages_received ON private_messages(recipient_id,sender_id,id);
CREATE INDEX messages_unread ON private_messages(recipient_id,is_read,sender_id);
UPDATE rosetta_rust_schema SET version=29 WHERE id=1;
