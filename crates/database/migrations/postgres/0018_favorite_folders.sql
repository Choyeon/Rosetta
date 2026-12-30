CREATE TABLE favorite_folders (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    description TEXT,
    is_public BOOLEAN NOT NULL DEFAULT FALSE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX favorite_folders_owner
    ON favorite_folders(user_id, sort_order, created_at DESC, id DESC);

-- Existing favorites, including recycled publications, start unfiled.
ALTER TABLE favorites ADD COLUMN folder_id BIGINT
    REFERENCES favorite_folders(id) ON DELETE SET NULL;
CREATE INDEX favorites_folder ON favorites(folder_id, user_id, created_at DESC, id DESC);
UPDATE rosetta_rust_schema SET version = 18 WHERE id = 1;
