-- Independent removals keep their own lifetime. Links follow the article
-- through its snapshot. If it is purged both links become NULL forever.
CREATE TABLE comment_trash (
    id BIGINT PRIMARY KEY NOT NULL CHECK (id > 0),
    comment_id BIGINT NOT NULL UNIQUE,
    deleted_by_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    deleted_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    post_id BIGINT REFERENCES posts(id) ON DELETE SET NULL,
    trash_id BIGINT REFERENCES post_trash(id) ON DELETE SET NULL,
    slug TEXT NOT NULL,
    user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    author_name TEXT NOT NULL,
    content TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending','approved','rejected','spam')),
    created_at TEXT NOT NULL,
    version BIGINT NOT NULL CHECK (version > 0),
    is_pinned BOOLEAN NOT NULL,
    updated_at TEXT,
    CHECK (post_id IS NULL OR trash_id IS NULL)
);
CREATE INDEX comment_trash_post ON comment_trash(post_id);
CREATE INDEX comment_trash_parent ON comment_trash(trash_id);
CREATE INDEX comment_trash_expiry ON comment_trash(expires_at);
UPDATE rosetta_rust_schema SET version=22 WHERE id=1;
