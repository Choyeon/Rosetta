CREATE TABLE seo_settings (
    name TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
UPDATE rosetta_rust_schema SET version = 31 WHERE id = 1;
