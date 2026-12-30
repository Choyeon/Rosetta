-- Likes belong to the comment, including time spent in either recycle bin.
ALTER TABLE comments ADD COLUMN likes_count BIGINT NOT NULL DEFAULT 0
    CHECK (likes_count >= 0 AND likes_count = CAST(likes_count AS BIGINT));
ALTER TABLE comment_trash ADD COLUMN likes_count BIGINT NOT NULL DEFAULT 0
    CHECK (likes_count >= 0 AND likes_count = CAST(likes_count AS BIGINT));
UPDATE rosetta_rust_schema SET version=24 WHERE id=1;
