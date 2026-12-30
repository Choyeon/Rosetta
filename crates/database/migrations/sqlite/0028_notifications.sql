-- Keep only the recipient and read state. Public text is resolved at read time.
CREATE TABLE notifications (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    recipient_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    comment_id BIGINT REFERENCES comments(id) ON DELETE CASCADE,
    archived_comment_id BIGINT REFERENCES comment_trash(comment_id) ON DELETE CASCADE,
    verb TEXT NOT NULL CHECK (verb IN ('post_comment_received','comment_reply_received')),
    is_read BOOLEAN NOT NULL DEFAULT FALSE CHECK (is_read IN (TRUE,FALSE)),
    CHECK ((comment_id IS NULL) <> (archived_comment_id IS NULL))
);
CREATE UNIQUE INDEX notifications_live ON notifications(comment_id,recipient_id);
CREATE UNIQUE INDEX notifications_archived ON notifications(archived_comment_id,recipient_id);
CREATE INDEX notifications_inbox ON notifications(recipient_id,is_read,id);
UPDATE rosetta_rust_schema SET version=28 WHERE id=1;
