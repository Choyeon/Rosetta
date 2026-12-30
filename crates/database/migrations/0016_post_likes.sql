-- A like follows one publication through the recycle bin. Counts are derived.
CREATE TABLE post_likes (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    post_id BIGINT REFERENCES posts(id) ON DELETE CASCADE,
    trash_id BIGINT REFERENCES post_trash(id) ON DELETE CASCADE,
    CHECK ((post_id IS NULL) <> (trash_id IS NULL))
);
CREATE UNIQUE INDEX likes_live ON post_likes(post_id, user_id);
CREATE UNIQUE INDEX likes_recycled ON post_likes(trash_id, user_id);
CREATE INDEX likes_by_user ON post_likes(user_id, post_id);
UPDATE rosetta_rust_schema SET version = 16 WHERE id = 1;
