-- The record keeps its own identity and save time across recycling.
CREATE TABLE favorites (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    post_id BIGINT REFERENCES posts(id) ON DELETE CASCADE,
    trash_id BIGINT REFERENCES post_trash(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    note TEXT,
    CHECK ((post_id IS NULL) <> (trash_id IS NULL))
);
CREATE UNIQUE INDEX favorites_live ON favorites(post_id, user_id);
CREATE UNIQUE INDEX favorites_recycled ON favorites(trash_id, user_id);
CREATE INDEX favorites_recent ON favorites(user_id, created_at DESC, id DESC);
UPDATE rosetta_rust_schema SET version = 17 WHERE id = 1;
