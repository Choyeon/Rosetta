-- Each channel has its own typed JSON fields. Visibility and order are queried in SQL.
CREATE TABLE content_entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    channel TEXT NOT NULL CHECK (channel IN ('announcement','hero')),
    fields TEXT NOT NULL,
    is_active BOOLEAN NOT NULL,
    sort_order BIGINT NOT NULL CHECK (sort_order >= 0),
    start_time TEXT,
    end_time TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    revision BIGINT NOT NULL DEFAULT 1,
    CHECK (start_time IS NULL OR end_time IS NULL OR start_time < end_time)
);
CREATE INDEX content_entries_order ON content_entries(channel, sort_order, created_at DESC, id DESC);
UPDATE rosetta_rust_schema SET version = 34 WHERE id = 1;
