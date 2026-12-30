CREATE TABLE guestbook_entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    author_name TEXT NOT NULL CHECK (length(author_name) BETWEEN 2 AND 30),
    author_email TEXT,
    author_website TEXT,
    avatar_source TEXT NOT NULL,
    network TEXT NOT NULL,
    content TEXT NOT NULL CHECK (length(content) BETWEEN 2 AND 3000),
    status TEXT NOT NULL CHECK (status IN ('approved','pending','rejected','spam')),
    is_pinned BOOLEAN NOT NULL DEFAULT FALSE,
    is_featured BOOLEAN NOT NULL DEFAULT FALSE,
    likes_count BIGINT NOT NULL DEFAULT 0 CHECK (likes_count >= 0),
    created_at TEXT NOT NULL,
    deleted_at TEXT
);
CREATE INDEX guestbook_order ON guestbook_entries(deleted_at, is_pinned DESC, is_featured DESC, created_at DESC, id DESC);
CREATE INDEX guestbook_network ON guestbook_entries(network, created_at DESC);
CREATE INDEX guestbook_member ON guestbook_entries(user_id);

-- Keep the moderation trail after a permanent deletion, without copying the message.
CREATE TABLE guestbook_audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    actor_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    entry_id BIGINT NOT NULL,
    action TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX guestbook_history ON guestbook_audit(entry_id, id);
UPDATE rosetta_rust_schema SET version = 41 WHERE id = 1;
