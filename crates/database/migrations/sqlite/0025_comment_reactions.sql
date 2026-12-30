-- Both keys use the original comment number. Independent recycling moves
-- the link before the old row is removed. Article recycling keeps it intact.
CREATE TABLE comment_reactions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    comment_id BIGINT REFERENCES comments(id) ON DELETE CASCADE,
    archived_comment_id BIGINT REFERENCES comment_trash(comment_id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    emoji TEXT NOT NULL CHECK (length(emoji) BETWEEN 1 AND 20 AND emoji NOT LIKE '%<%' AND emoji NOT LIKE '%>%'),
    created_at TEXT NOT NULL,
    CHECK ((comment_id IS NULL) <> (archived_comment_id IS NULL))
);
CREATE UNIQUE INDEX reactions_live ON comment_reactions(comment_id,user_id,emoji);
CREATE UNIQUE INDEX reactions_archived ON comment_reactions(archived_comment_id,user_id,emoji);
CREATE INDEX reactions_owner ON comment_reactions(user_id);
UPDATE rosetta_rust_schema SET version=25 WHERE id=1;
