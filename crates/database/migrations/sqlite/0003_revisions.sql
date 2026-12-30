CREATE TABLE post_revisions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    post_slug TEXT NOT NULL REFERENCES posts(slug) ON DELETE CASCADE,
    revision_number INTEGER NOT NULL CHECK (revision_number > 0),
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    word_count INTEGER NOT NULL CHECK (word_count >= 0),
    saved_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (post_slug, revision_number)
);
UPDATE rosetta_rust_schema SET version = 3 WHERE id = 1;
