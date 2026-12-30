-- One sequence for both engines, independent of account and article versions.
CREATE TABLE title_clock (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    last_id BIGINT NOT NULL CHECK (last_id >= 0)
);
INSERT INTO title_clock VALUES (1, 0);
CREATE TABLE user_titles (
    id BIGINT NOT NULL PRIMARY KEY CHECK (id > 0),
    version BIGINT NOT NULL CHECK (version > 0),
    name TEXT NOT NULL,
    color TEXT NOT NULL,
    icon TEXT,
    description TEXT,
    created_at TEXT NOT NULL
);
ALTER TABLE users ADD COLUMN title_id BIGINT REFERENCES user_titles(id) ON DELETE SET NULL;
ALTER TABLE users ADD COLUMN title_version BIGINT NOT NULL DEFAULT 0 CHECK (title_version >= 0);
CREATE INDEX users_title_id ON users(title_id);
UPDATE rosetta_rust_schema SET version = 11 WHERE id = 1;
