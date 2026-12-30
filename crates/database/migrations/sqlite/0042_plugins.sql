CREATE TABLE plugins (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    slug TEXT NOT NULL UNIQUE,
    manifest TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('local','upload','remote')),
    status TEXT NOT NULL CHECK (status IN ('installed','active','inactive','error')),
    settings TEXT NOT NULL DEFAULT '{}',
    installed_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    activated_at TEXT
);
CREATE TABLE plugin_audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    actor_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    slug TEXT NOT NULL,
    action TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX plugin_history ON plugin_audit(slug,id);
UPDATE rosetta_rust_schema SET version = 42 WHERE id = 1;
