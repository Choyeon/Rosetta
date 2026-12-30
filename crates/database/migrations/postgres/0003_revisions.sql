CREATE TABLE post_revisions (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    post_slug TEXT NOT NULL REFERENCES posts(slug) ON DELETE CASCADE,
    revision_number BIGINT NOT NULL CHECK (revision_number > 0),
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    word_count BIGINT NOT NULL CHECK (word_count >= 0),
    saved_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (post_slug, revision_number)
);
UPDATE rosetta_rust_schema SET version = 3 WHERE id = 1;
