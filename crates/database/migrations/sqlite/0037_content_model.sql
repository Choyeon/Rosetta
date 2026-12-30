CREATE TABLE standalone_pages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    slug TEXT NOT NULL CHECK (length(slug) BETWEEN 1 AND 200),
    title TEXT NOT NULL,
    content TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('draft','published')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    revision BIGINT NOT NULL DEFAULT 1
);
CREATE UNIQUE INDEX standalone_slug ON standalone_pages(slug);
CREATE INDEX standalone_latest ON standalone_pages(created_at DESC, id DESC);

CREATE TABLE page_trash (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    page_id BIGINT NOT NULL,
    slug TEXT NOT NULL,
    title TEXT NOT NULL,
    content TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('draft','published')),
    deleted_by_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    deleted_at TEXT NOT NULL,
    expires_at BIGINT NOT NULL
);
CREATE INDEX page_expiry ON page_trash(expires_at);

CREATE TABLE content_types (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    icon TEXT,
    description TEXT,
    fields TEXT NOT NULL,
    revision BIGINT NOT NULL DEFAULT 1
);
CREATE UNIQUE INDEX content_type_key ON content_types(key);
CREATE TABLE post_content_types (
    post_id BIGINT NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
    type_id BIGINT NOT NULL REFERENCES content_types(id) ON DELETE RESTRICT
);
CREATE UNIQUE INDEX post_content_owner ON post_content_types(post_id);
CREATE INDEX post_content_type ON post_content_types(type_id);
UPDATE rosetta_rust_schema SET version = 37 WHERE id = 1 AND version = 36;
