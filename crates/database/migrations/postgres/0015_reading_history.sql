-- A reading belongs to exactly one live or recycled article, never to its URL.
CREATE TABLE reading_history (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    post_id BIGINT REFERENCES posts(id) ON DELETE CASCADE,
    trash_id BIGINT REFERENCES post_trash(id) ON DELETE CASCADE,
    viewed_at TEXT NOT NULL,
    CHECK ((post_id IS NULL) <> (trash_id IS NULL))
);
CREATE UNIQUE INDEX history_live ON reading_history(post_id, user_id);
CREATE UNIQUE INDEX history_recycled ON reading_history(trash_id, user_id);
CREATE INDEX history_recent ON reading_history(user_id, viewed_at DESC, id DESC);
UPDATE rosetta_rust_schema SET version = 15 WHERE id = 1;
