CREATE TABLE albums (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    author_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
    description TEXT CHECK (length(description) <= 2000),
    cover TEXT CHECK (length(cover) <= 500),
    sort_order BIGINT NOT NULL DEFAULT 0 CHECK (sort_order >= 0),
    is_published BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE photos (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    album_id BIGINT NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    title TEXT CHECK (length(title) <= 200),
    description TEXT CHECK (length(description) <= 2000),
    url TEXT NOT NULL CHECK (length(url) BETWEEN 1 AND 500),
    sort_order BIGINT NOT NULL DEFAULT 0 CHECK (sort_order >= 0),
    created_at TEXT NOT NULL
);

CREATE INDEX albums_order ON albums(is_published, sort_order, created_at DESC, id DESC);
CREATE INDEX albums_cover ON albums(cover);
CREATE INDEX photos_url ON photos(url);
CREATE INDEX photos_order ON photos(album_id, sort_order, id);
UPDATE rosetta_rust_schema SET version = 33 WHERE id = 1;
