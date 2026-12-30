CREATE TABLE rosetta_rust_schema (
    version INTEGER PRIMARY KEY CHECK (version = 1)
);

CREATE TABLE site (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    name TEXT NOT NULL CHECK (length(trim(name)) > 0)
);

CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    username TEXT NOT NULL UNIQUE CHECK (length(trim(username)) > 0),
    password_hash TEXT NOT NULL CHECK (length(password_hash) > 0)
);

CREATE TABLE posts (
    id INTEGER PRIMARY KEY,
    author_id INTEGER NOT NULL REFERENCES users(id),
    slug TEXT NOT NULL UNIQUE CHECK (length(trim(slug)) > 0),
    title TEXT NOT NULL CHECK (length(trim(title)) > 0),
    body TEXT NOT NULL,
    excerpt TEXT NOT NULL,
    word_count INTEGER NOT NULL CHECK (word_count >= 0),
    published_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX posts_latest ON posts(published_at DESC, id DESC);
INSERT INTO rosetta_rust_schema (version) VALUES (1);
