-- The open flag travels with the comment. Only one target of each report
-- exists at a time, including when the original article is in the trash.
ALTER TABLE comments ADD COLUMN reported_at TEXT;
ALTER TABLE comment_trash ADD COLUMN reported_at TEXT;
CREATE INDEX comments_reported ON comments(reported_at);
CREATE TABLE comment_reports (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    comment_id BIGINT REFERENCES comments(id) ON DELETE CASCADE,
    archived_comment_id BIGINT REFERENCES comment_trash(comment_id) ON DELETE CASCADE,
    reporter_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    reporter_ip TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('spam','abuse','offtopic','other')),
    detail TEXT CHECK (length(detail) <= 500),
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','handled','dismissed')),
    created_at TEXT NOT NULL,
    handled_at TEXT,
    handled_by_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    CHECK ((comment_id IS NULL) <> (archived_comment_id IS NULL)),
    CHECK ((status='open') = (handled_at IS NULL)),
    CHECK (status<>'open' OR handled_by_id IS NULL)
);
CREATE INDEX reports_queue ON comment_reports(status,created_at,id);
CREATE INDEX reports_live ON comment_reports(comment_id,status,reporter_user_id,reporter_ip,created_at);
CREATE INDEX reports_archived ON comment_reports(archived_comment_id);
UPDATE rosetta_rust_schema SET version=26 WHERE id=1;
