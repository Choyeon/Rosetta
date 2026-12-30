-- Public rows can disappear or change SQLite rowid. Keep an owner-only ID for
-- the whole lifetime of a post, including time spent as an unpublished draft.
CREATE TABLE post_keys (
    id BIGINT NOT NULL PRIMARY KEY CHECK (id > 0),
    slug TEXT NOT NULL UNIQUE,
    revision BIGINT NOT NULL CHECK (revision >= id),
    -- Used only until the first publication creates a posts row.
    pending_pin BOOLEAN NOT NULL DEFAULT FALSE
);
INSERT INTO post_keys (id, slug, revision)
SELECT n, slug, n FROM (
    SELECT ROW_NUMBER() OVER (ORDER BY slug) AS n, slug
    FROM (SELECT slug FROM posts UNION SELECT slug FROM post_drafts) AS articles
) AS numbered;
CREATE INDEX post_keys_latest ON post_keys(revision DESC, id DESC);
ALTER TABLE posts ADD COLUMN is_pinned BOOLEAN NOT NULL DEFAULT FALSE;
CREATE INDEX posts_pinned_latest ON posts(is_pinned DESC, published_at DESC, id DESC)
    WHERE NOT withdrawn;
ALTER TABLE post_trash ADD COLUMN is_pinned BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE term_keys (
    id BIGINT NOT NULL PRIMARY KEY CHECK (id > 0),
    kind TEXT NOT NULL,
    slug TEXT NOT NULL,
    UNIQUE (kind, slug),
    FOREIGN KEY (kind, slug) REFERENCES terms(kind, slug) ON DELETE CASCADE
);
INSERT INTO term_keys (id, kind, slug)
SELECT ROW_NUMBER() OVER (ORDER BY kind, slug), kind, slug FROM terms;

-- Do not rewrite existing draft versions, generation tokens or trash IDs.
UPDATE draft_clock SET version = (
    SELECT MAX(n) FROM (
        SELECT version AS n FROM draft_clock UNION ALL
        SELECT MAX(id) FROM post_keys UNION ALL SELECT MAX(id) FROM term_keys
    ) AS counters
) WHERE id = 1;
UPDATE rosetta_rust_schema SET version = 7 WHERE id = 1;
