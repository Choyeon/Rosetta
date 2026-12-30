-- Keep versions after discard and publication so a stale form cannot replace a
-- newly created draft with the same slug. Deleting a term also advances this clock.
CREATE TABLE draft_clock (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    version BIGINT NOT NULL CHECK (version >= 0)
);
INSERT INTO draft_clock (id, version) VALUES (1, 0);

CREATE TABLE post_drafts (
    slug TEXT PRIMARY KEY NOT NULL CHECK (length(trim(slug)) > 0),
    author_id BIGINT NOT NULL REFERENCES users(id),
    post_slug TEXT REFERENCES posts(slug) ON DELETE CASCADE,
    base_version TEXT,
    version BIGINT NOT NULL CHECK (version > 0),
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    saved_at TEXT NOT NULL,
    CHECK ((post_slug IS NULL AND base_version IS NULL)
        OR (post_slug IS NOT NULL AND post_slug = slug AND base_version IS NOT NULL))
);
CREATE INDEX post_drafts_latest ON post_drafts(version DESC, slug);
CREATE INDEX post_drafts_by_post ON post_drafts(post_slug);

CREATE TABLE draft_terms (
    post_slug TEXT NOT NULL REFERENCES post_drafts(slug) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    term_slug TEXT NOT NULL,
    PRIMARY KEY (post_slug, kind, term_slug),
    FOREIGN KEY (kind, term_slug) REFERENCES terms(kind, slug) ON DELETE CASCADE
);
CREATE UNIQUE INDEX draft_terms_one_category ON draft_terms(post_slug) WHERE kind = 'category';
CREATE INDEX draft_terms_by_term ON draft_terms(kind, term_slug, post_slug);

UPDATE rosetta_rust_schema SET version = 4 WHERE id = 1;
