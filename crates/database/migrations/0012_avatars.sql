-- SQLite stores bound bytes as BLOB even for the PostgreSQL BYTEA declaration.
-- One preview and one saved image per account. Never retain the original file.
CREATE TABLE user_avatars (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    pending BOOLEAN NOT NULL,
    url TEXT NOT NULL,
    jpeg BYTEA NOT NULL CHECK (length(jpeg) BETWEEN 1 AND 1048576),
    PRIMARY KEY (user_id, pending)
);
CREATE UNIQUE INDEX user_avatars_url ON user_avatars(url);
UPDATE rosetta_rust_schema SET version = 12 WHERE id = 1;
