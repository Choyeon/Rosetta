-- The installer has always allocated user 1 explicitly on both engines.
ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'subscriber'
    CHECK (role IN ('subscriber','contributor','author','editor','admin','super_admin'));
ALTER TABLE users ADD COLUMN is_active BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE users ADD COLUMN is_banned BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE users ADD COLUMN version BIGINT NOT NULL DEFAULT 1 CHECK (version > 0);
UPDATE users SET role = 'super_admin' WHERE id = 1;
CREATE INDEX posts_by_author ON posts(author_id, is_pinned DESC, published_at DESC, id DESC) WHERE NOT withdrawn;
CREATE INDEX drafts_by_author ON post_drafts(author_id, version DESC);
UPDATE rosetta_rust_schema SET version = 8 WHERE id = 1;
