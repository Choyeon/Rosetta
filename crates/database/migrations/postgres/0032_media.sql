CREATE TABLE media (
    id BIGSERIAL PRIMARY KEY,
    category TEXT NOT NULL DEFAULT 'uploads',
    storage_name TEXT NOT NULL,
    filename TEXT NOT NULL,
    file_type TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    file_size BIGINT NOT NULL CHECK (file_size >= 0),
    title TEXT,
    alt_text TEXT,
    description TEXT,
    width BIGINT CHECK (width IS NULL OR width > 0),
    height BIGINT CHECK (height IS NULL OR height > 0),
    sizes TEXT,
    content BYTEA NOT NULL,
    uploaded_by_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE (category, storage_name)
);

CREATE INDEX media_created ON media(created_at DESC, id DESC);
CREATE INDEX media_type ON media(file_type, created_at DESC, id DESC);
UPDATE rosetta_rust_schema SET version = 32 WHERE id = 1;
