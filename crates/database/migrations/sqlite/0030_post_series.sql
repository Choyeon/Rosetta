CREATE TABLE post_series (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    title_en TEXT NOT NULL DEFAULT '',
    title_ja TEXT NOT NULL DEFAULT '',
    title_zh_hant TEXT NOT NULL DEFAULT '',
    description TEXT,
    description_en TEXT,
    description_ja TEXT,
    description_zh_hant TEXT,
    slug TEXT NOT NULL UNIQUE CHECK (length(trim(slug)) > 0),
    cover_image TEXT,
    is_active BOOLEAN NOT NULL DEFAULT TRUE CHECK (is_active IN (TRUE,FALSE)),
    sort_order INTEGER NOT NULL DEFAULT 0 CHECK (sort_order >= 0),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

ALTER TABLE posts ADD COLUMN series_id BIGINT REFERENCES post_series(id) ON DELETE SET NULL;
ALTER TABLE posts ADD COLUMN series_order INTEGER NOT NULL DEFAULT 0 CHECK (series_order >= 0);
ALTER TABLE post_drafts ADD COLUMN series_id BIGINT REFERENCES post_series(id) ON DELETE SET NULL;
ALTER TABLE post_drafts ADD COLUMN series_order INTEGER NOT NULL DEFAULT 0 CHECK (series_order >= 0);
ALTER TABLE post_trash ADD COLUMN series_id BIGINT REFERENCES post_series(id) ON DELETE SET NULL;
ALTER TABLE post_trash ADD COLUMN series_order INTEGER NOT NULL DEFAULT 0 CHECK (series_order >= 0);
ALTER TABLE post_trash ADD COLUMN draft_series_id BIGINT REFERENCES post_series(id) ON DELETE SET NULL;
ALTER TABLE post_trash ADD COLUMN draft_series_order INTEGER NOT NULL DEFAULT 0 CHECK (draft_series_order >= 0);
CREATE INDEX drafts_series ON post_drafts(series_id, post_slug);
CREATE INDEX posts_series ON posts(series_id, series_order, published_at DESC, id DESC);
UPDATE rosetta_rust_schema SET version=30 WHERE id=1;
