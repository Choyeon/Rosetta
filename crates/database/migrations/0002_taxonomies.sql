CREATE TABLE terms (
    kind TEXT NOT NULL CHECK (kind IN ('category', 'tag')),
    slug TEXT NOT NULL CHECK (length(trim(slug)) > 0),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    name_en TEXT NOT NULL DEFAULT '',
    name_ja TEXT NOT NULL DEFAULT '',
    name_zh_hant TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (kind, slug)
);

CREATE TABLE post_terms (
    post_slug TEXT NOT NULL REFERENCES posts(slug) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    term_slug TEXT NOT NULL,
    PRIMARY KEY (post_slug, kind, term_slug),
    FOREIGN KEY (kind, term_slug) REFERENCES terms(kind, slug) ON DELETE CASCADE
);
CREATE UNIQUE INDEX post_terms_one_category ON post_terms(post_slug) WHERE kind = 'category';
CREATE INDEX post_terms_by_term ON post_terms(kind, term_slug, post_slug);

-- v1 constrained version to exactly 1. Only replace the singleton marker.
DROP TABLE rosetta_rust_schema;
CREATE TABLE rosetta_rust_schema (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    version INTEGER NOT NULL CHECK (version > 0)
);
INSERT INTO rosetta_rust_schema (id, version) VALUES (1, 2);
