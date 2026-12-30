-- Zero keeps the edit tokens of v4 installations valid. New lifecycle
-- generations and trash IDs come from the same persistent clock as drafts.
ALTER TABLE posts ADD COLUMN generation BIGINT NOT NULL DEFAULT 0 CHECK (generation >= 0);
ALTER TABLE posts ADD COLUMN withdrawn BOOLEAN NOT NULL DEFAULT FALSE;
CREATE INDEX posts_generation ON posts(generation);
DROP INDEX IF EXISTS posts_latest;
CREATE INDEX posts_latest ON posts(published_at DESC, id DESC) WHERE NOT withdrawn;

-- A snapshot releases its slug. The same address may subsequently be used
-- and trashed again, so all children refer to the immutable trash ID.
CREATE TABLE post_trash (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id > 0),
    slug TEXT NOT NULL,
    deleted_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    published BOOLEAN NOT NULL,
    author_id BIGINT REFERENCES users(id),
    title TEXT,
    body TEXT,
    excerpt TEXT,
    word_count BIGINT,
    published_at TEXT,
    draft_author_id BIGINT REFERENCES users(id),
    draft_title TEXT,
    draft_body TEXT,
    draft_saved_at TEXT,
    base_version TEXT,
    CHECK (published OR draft_author_id IS NOT NULL),
    CHECK (NOT published OR author_id IS NOT NULL),
    CHECK ((author_id IS NOT NULL AND draft_author_id IS NOT NULL) = (base_version IS NOT NULL)),
    CHECK (author_id IS NULL OR (title IS NOT NULL AND body IS NOT NULL
        AND excerpt IS NOT NULL AND word_count IS NOT NULL AND published_at IS NOT NULL)),
    CHECK (draft_author_id IS NULL OR (draft_title IS NOT NULL AND draft_body IS NOT NULL
        AND draft_saved_at IS NOT NULL))
);
CREATE INDEX post_trash_expiry ON post_trash(expires_at);

-- Deleting a term detaches it even from snapshots. A newly created term
-- with the same slug must never inherit the old assignments on restore.
CREATE TABLE trash_terms (
    trash_id BIGINT NOT NULL REFERENCES post_trash(id) ON DELETE CASCADE,
    draft BOOLEAN NOT NULL,
    kind TEXT NOT NULL,
    term_slug TEXT NOT NULL,
    PRIMARY KEY (trash_id, draft, kind, term_slug),
    FOREIGN KEY (kind, term_slug) REFERENCES terms(kind, slug) ON DELETE CASCADE
);
CREATE INDEX trash_terms_by_term ON trash_terms(kind, term_slug);

CREATE TABLE trash_revisions (
    trash_id BIGINT NOT NULL REFERENCES post_trash(id) ON DELETE CASCADE,
    id BIGINT NOT NULL,
    revision_number BIGINT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    word_count BIGINT NOT NULL,
    saved_at TEXT NOT NULL,
    PRIMARY KEY (trash_id, id)
);

UPDATE rosetta_rust_schema SET version = 5 WHERE id = 1;
