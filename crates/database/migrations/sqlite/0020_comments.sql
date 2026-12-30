-- A root belongs to one live article or one recycle-bin snapshot.
CREATE TABLE comments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    post_id BIGINT REFERENCES posts(id) ON DELETE CASCADE,
    trash_id BIGINT REFERENCES post_trash(id) ON DELETE CASCADE,
    author_name TEXT NOT NULL CHECK (length(author_name) BETWEEN 1 AND 30),
    content TEXT NOT NULL CHECK (length(content) BETWEEN 2 AND 3000),
    status TEXT NOT NULL CHECK (status IN ('pending','approved','rejected','spam')),
    created_at TEXT NOT NULL,
    CHECK ((post_id IS NULL) <> (trash_id IS NULL))
);
CREATE INDEX comments_owner ON comments(user_id,created_at DESC,id DESC);
CREATE INDEX comments_post ON comments(post_id,status,created_at DESC,id DESC);
CREATE INDEX comments_recent ON comments(post_id,user_id,created_at DESC);
CREATE INDEX comments_trash ON comments(trash_id);
UPDATE rosetta_rust_schema SET version=20 WHERE id=1;
