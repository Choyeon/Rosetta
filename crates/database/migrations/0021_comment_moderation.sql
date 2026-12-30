-- Keep the review revision independent of the post's publication clock.
ALTER TABLE comments ADD COLUMN version BIGINT NOT NULL DEFAULT 1 CHECK (version > 0);
ALTER TABLE comments ADD COLUMN is_pinned BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE comments ADD COLUMN updated_at TEXT;
CREATE INDEX comments_queue ON comments(status,created_at DESC,id DESC);
CREATE INDEX comments_latest ON comments(created_at DESC,id DESC);
CREATE INDEX comments_thread ON comments(post_id,status,is_pinned DESC,created_at DESC,id DESC);
UPDATE rosetta_rust_schema SET version=21 WHERE id=1;
