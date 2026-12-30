CREATE TABLE themes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    slug TEXT NOT NULL,
    manifest TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('local','market','upload')),
    mods TEXT NOT NULL,
    active_slot BIGINT CHECK (active_slot IS NULL OR active_slot = 1),
    installed_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    activated_at TEXT
);
CREATE UNIQUE INDEX theme_slug ON themes(slug);
-- Both engines allow many NULLs, but only one claim on the active slot.
CREATE UNIQUE INDEX theme_active ON themes(active_slot);
CREATE TABLE theme_audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    actor_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    slug TEXT NOT NULL,
    action TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX theme_history ON theme_audit(slug,id);
UPDATE rosetta_rust_schema SET version = 44 WHERE id = 1;
