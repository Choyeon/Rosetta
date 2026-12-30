-- A surviving reply becomes a root when its parent is deleted. The snapshot
-- stores a historical ID, which may no longer exist at restoration time.
ALTER TABLE comments ADD COLUMN parent_id BIGINT REFERENCES comments(id) ON DELETE SET NULL
    CHECK (parent_id IS NULL OR parent_id <> id);
ALTER TABLE comment_trash ADD COLUMN parent_id BIGINT
    CHECK (parent_id IS NULL OR parent_id <> comment_id);
CREATE INDEX comments_replies ON comments(parent_id,post_id,created_at,id);
CREATE INDEX comments_roots ON comments(post_id,parent_id,is_pinned DESC,created_at DESC,id DESC);
UPDATE rosetta_rust_schema SET version=23 WHERE id=1;
