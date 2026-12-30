-- A cover and an avatar can be staged and replaced independently.
CREATE TABLE user_covers (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    pending BOOLEAN NOT NULL,
    url TEXT NOT NULL,
    jpeg BYTEA NOT NULL CHECK (length(jpeg) BETWEEN 1 AND 3145728),
    PRIMARY KEY (user_id, pending)
);
CREATE UNIQUE INDEX user_covers_url ON user_covers(url);
UPDATE rosetta_rust_schema SET version = 13 WHERE id = 1;
